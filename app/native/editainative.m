#import <AppKit/AppKit.h>
#import <AVFoundation/AVFoundation.h>
#import <CoreImage/CoreImage.h>
#import <ImageIO/ImageIO.h>
#import <CoreVideo/CoreVideo.h>
#include <math.h>
#include <unistd.h>
#include "editainative.h"

#pragma clang diagnostic ignored "-Wdeprecated-declarations"

static char *dup_str(NSString *s) { return strdup(s.UTF8String ?: ""); }
static char *dup_json(id obj) {
    NSData *d = [NSJSONSerialization dataWithJSONObject:obj options:0 error:nil];
    return dup_str([[NSString alloc] initWithData:d encoding:NSUTF8StringEncoding]);
}
static NSString *err_json(NSString *m) { return [NSString stringWithFormat:@"{\"error\":%@}", [[NSString alloc] initWithData:[NSJSONSerialization dataWithJSONObject:@[m] options:0 error:nil] encoding:NSUTF8StringEncoding]]; }

void ea_free(void *p) { free(p); }

// AppKit keeps re-inserting AutoFill into any menu titled "Edit"; remove it whenever a menu opens.
static void strip_autofill(void) {
    for (NSMenuItem *top in NSApp.mainMenu.itemArray) {
        if (![top.title isEqualToString:@"Edit"]) continue;
        NSMenu *m = top.submenu;
        for (NSInteger i = (NSInteger)m.numberOfItems - 1; i >= 0; i--) {
            NSString *t = [m itemAtIndex:i].title;
            if ([t isEqualToString:@"AutoFill"] || [t hasPrefix:@"Start Dictation"] || [t hasPrefix:@"Emoji"]) [m removeItemAtIndex:i];
        }
        while (m.numberOfItems > 0 && [m itemAtIndex:m.numberOfItems - 1].isSeparatorItem) [m removeItemAtIndex:m.numberOfItems - 1];
    }
}

void ea_trim_edit_menu(void) {
    [[NSNotificationCenter defaultCenter] addObserverForName:NSMenuDidBeginTrackingNotification object:nil queue:nil usingBlock:^(NSNotification *n) { strip_autofill(); }];
    [[NSNotificationCenter defaultCenter] addObserverForName:NSApplicationDidBecomeActiveNotification object:nil queue:nil usingBlock:^(NSNotification *n) { strip_autofill(); }];
    dispatch_async(dispatch_get_main_queue(), ^{ strip_autofill(); });
    NSUserDefaults *d = [NSUserDefaults standardUserDefaults];
    [d setBool:YES forKey:@"NSDisabledDictationMenuItem"];
    [d setBool:YES forKey:@"NSDisabledCharacterPaletteMenuItem"];
    [d setBool:NO forKey:@"NSAutoFillHeuristicControllerEnabled"];
}

static NSMutableDictionary<NSString *, AVURLAsset *> *asset_cache(void) {
    static NSMutableDictionary *c; static dispatch_once_t once;
    dispatch_once(&once, ^{ c = [NSMutableDictionary dictionary]; });
    return c;
}

static AVURLAsset *open_asset(const char *path) {
    NSString *p = [NSString stringWithUTF8String:path];
    NSMutableDictionary *c = asset_cache();
    @synchronized (c) {
        AVURLAsset *a = c[p];
        if (!a) {
            a = [AVURLAsset URLAssetWithURL:[NSURL fileURLWithPath:p] options:@{AVURLAssetPreferPreciseDurationAndTimingKey: @YES}];
            c[p] = a;
        }
        return a;
    }
}

char *ea_probe(const char *path) {
    @autoreleasepool {
        AVURLAsset *a = open_asset(path);
        AVAssetTrack *v = [[a tracksWithMediaType:AVMediaTypeVideo] firstObject];
        if (!v) return dup_str(err_json(@"no video track in this file"));
        CGSize sz = CGRectApplyAffineTransform(CGRectMake(0, 0, v.naturalSize.width, v.naturalSize.height), v.preferredTransform).size;
        double dur = CMTimeGetSeconds(a.duration);
        BOOL audio = [a tracksWithMediaType:AVMediaTypeAudio].count > 0;
        return dup_json(@{@"durationMs": @((long long)llround(dur * 1000)), @"width": @((int)fabs(sz.width)), @"height": @((int)fabs(sz.height)),
                          @"fps": @(v.nominalFrameRate), @"hasAudio": @(audio)});
    }
}

float *ea_decode_audio(const char *path, size_t *n_samples, ea_progress cb, void *ud, char **err) {
    @autoreleasepool {
        *n_samples = 0;
        AVURLAsset *a = open_asset(path);
        AVAssetTrack *t = [[a tracksWithMediaType:AVMediaTypeAudio] firstObject];
        if (!t) { *err = dup_str(@"this file has no audio track"); return NULL; }
        NSError *e = nil;
        AVAssetReader *r = [[AVAssetReader alloc] initWithAsset:a error:&e];
        if (!r) { *err = dup_str(e.localizedDescription ?: @"cannot read file"); return NULL; }
        NSDictionary *set = @{AVFormatIDKey: @(kAudioFormatLinearPCM), AVSampleRateKey: @16000, AVNumberOfChannelsKey: @1,
                              AVLinearPCMBitDepthKey: @32, AVLinearPCMIsFloatKey: @YES, AVLinearPCMIsBigEndianKey: @NO,
                              AVLinearPCMIsNonInterleaved: @NO};
        AVAssetReaderTrackOutput *o = [AVAssetReaderTrackOutput assetReaderTrackOutputWithTrack:t outputSettings:set];
        o.alwaysCopiesSampleData = NO;
        [r addOutput:o];
        if (![r startReading]) { *err = dup_str(r.error.localizedDescription ?: @"cannot decode audio"); return NULL; }
        double dur = CMTimeGetSeconds(a.duration);
        size_t cap = (size_t)(MAX(dur, 1.0) * 16000.0) + 64000, len = 0;
        float *buf = malloc(cap * sizeof(float));
        CMSampleBufferRef sb;
        int tick = 0;
        while ((sb = [o copyNextSampleBuffer])) {
            CMBlockBufferRef bb = CMSampleBufferGetDataBuffer(sb);
            size_t bytes = CMBlockBufferGetDataLength(bb);
            size_t n = bytes / sizeof(float);
            if (len + n > cap) { cap = (len + n) * 3 / 2; buf = realloc(buf, cap * sizeof(float)); }
            CMBlockBufferCopyDataBytes(bb, 0, bytes, buf + len);
            len += n;
            if (++tick % 64 == 0 && cb && dur > 0) {
                if (cb(MIN(100.0, len / 16000.0 / dur * 100.0), ud)) { CFRelease(sb); [r cancelReading]; free(buf); *err = dup_str(@"cancelled"); return NULL; }
            }
            CFRelease(sb);
        }
        if (r.status == AVAssetReaderStatusFailed) { free(buf); *err = dup_str(r.error.localizedDescription ?: @"audio decode failed"); return NULL; }
        *n_samples = len;
        return buf;
    }
}

// ---------------------------------------------------------------- thumbnails

char *ea_thumbs(const char *path, int step_ms, int out_h, const char *out_dir, ea_progress cb, void *ud) {
    @autoreleasepool {
        AVURLAsset *a = open_asset(path);
        double dur_ms = CMTimeGetSeconds(a.duration) * 1000.0;
        NSString *dir = [NSString stringWithUTF8String:out_dir];
        [[NSFileManager defaultManager] createDirectoryAtPath:dir withIntermediateDirectories:YES attributes:nil error:nil];
        AVAssetImageGenerator *g = [[AVAssetImageGenerator alloc] initWithAsset:a];
        g.appliesPreferredTrackTransform = YES;
        // keyframes are good enough for a filmstrip and far faster than exact frames
        g.requestedTimeToleranceBefore = CMTimeMakeWithSeconds(step_ms / 2000.0, 600);
        g.requestedTimeToleranceAfter = CMTimeMakeWithSeconds(step_ms / 2000.0, 600);
        int side = (int)ceil(out_h * 16.0 / 9.0);
        g.maximumSize = CGSizeMake(side, side);
        long n = (long)(dur_ms / step_ms) + 1;
        NSMutableArray *times = [NSMutableArray arrayWithCapacity:n];
        for (long i = 0; i < n; i++) [times addObject:[NSValue valueWithCMTime:CMTimeMakeWithSeconds(MIN(i * (double)step_ms, MAX(dur_ms - 100, 0)) / 1000.0, 600)]];
        dispatch_semaphore_t done = dispatch_semaphore_create(0);
        __block long finished = 0;
        __block BOOL cancelled = NO;
        __block NSString *firstErr = nil;
        [g generateCGImagesAsynchronouslyForTimes:times completionHandler:^(CMTime req, CGImageRef img, CMTime actual, AVAssetImageGeneratorResult result, NSError *err) {
            long idx = llround(CMTimeGetSeconds(req) * 1000.0 / step_ms);
            if (result == AVAssetImageGeneratorSucceeded && img) {
                NSURL *u = [NSURL fileURLWithPath:[dir stringByAppendingFormat:@"/%ld.jpg", idx]];
                CGImageDestinationRef d = CGImageDestinationCreateWithURL((__bridge CFURLRef)u, CFSTR("public.jpeg"), 1, NULL);
                if (d) {
                    CGImageDestinationAddImage(d, img, (__bridge CFDictionaryRef)@{(id)kCGImageDestinationLossyCompressionQuality: @0.78});
                    CGImageDestinationFinalize(d);
                    CFRelease(d);
                }
            } else if (result == AVAssetImageGeneratorFailed && !firstErr) {
                firstErr = err.localizedDescription;
            }
            long f;
            @synchronized (times) { f = ++finished; }
            if (cb && f % 8 == 0) { if (cb(MIN(100.0, f * 100.0 / n), ud)) { cancelled = YES; [g cancelAllCGImageGeneration]; } }
            if (f >= n || result == AVAssetImageGeneratorCancelled) dispatch_semaphore_signal(done);
        }];
        dispatch_semaphore_wait(done, DISPATCH_TIME_FOREVER);
        if (cancelled) return dup_str(@"cancelled");
        return NULL;
    }
}

// ---------------------------------------------------------------- proxies

// A 720p H.264 copy of a take's picture for editing (no sound: sound always comes from the
// original or the song). Read and re-encoded frame by frame, so every frame keeps its time: a moment
// in the original is the same moment in the proxy. The bitrate follows the picture size and frame
// rate (about 0.1 bit per pixel, ~2.8 Mbps at 720p30) and is an average, so simple shots come out
// smaller; a keyframe every second keeps scrubbing quick.
char *ea_proxy(const char *path, const char *out_c, ea_progress cb, void *ud) {
    @autoreleasepool {
        AVURLAsset *a = [AVURLAsset URLAssetWithURL:[NSURL fileURLWithPath:[NSString stringWithUTF8String:path]] options:@{AVURLAssetPreferPreciseDurationAndTimingKey: @YES}];
        AVAssetTrack *vt = [[a tracksWithMediaType:AVMediaTypeVideo] firstObject];
        if (!vt) return dup_str(@"no picture in this file");
        CGSize nat = vt.naturalSize;
        double longE = MAX(nat.width, nat.height), shortE = MIN(nat.width, nat.height);
        if (longE < 2 || shortE < 2) return dup_str(@"this picture has no size");
        double sc = MIN(1.0, MIN(1280.0 / longE, 720.0 / shortE));
        int w = MAX(2, (int)llround(nat.width * sc) & ~1), h = MAX(2, (int)llround(nat.height * sc) & ~1);
        double fps = vt.nominalFrameRate > 1 ? vt.nominalFrameRate : 30.0;
        double bitrate = MIN(8e6, MAX(5e5, w * (double)h * fps * 0.1));

        NSError *e = nil;
        AVAssetReader *r = [AVAssetReader assetReaderWithAsset:a error:&e];
        if (!r) return dup_str(e.localizedDescription ?: @"cannot read this file");
        AVAssetReaderTrackOutput *ro = [AVAssetReaderTrackOutput assetReaderTrackOutputWithTrack:vt outputSettings:@{(id)kCVPixelBufferPixelFormatTypeKey: @(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange)}];
        ro.alwaysCopiesSampleData = NO;
        if (![r canAddOutput:ro]) return dup_str(@"cannot decode this file");
        [r addOutput:ro];

        NSURL *outURL = [NSURL fileURLWithPath:[NSString stringWithUTF8String:out_c]];
        [[NSFileManager defaultManager] removeItemAtURL:outURL error:nil];
        AVAssetWriter *wr = [AVAssetWriter assetWriterWithURL:outURL fileType:AVFileTypeMPEG4 error:&e];
        if (!wr) return dup_str(e.localizedDescription ?: @"cannot write the proxy");
        NSDictionary *vs = @{
            AVVideoCodecKey: AVVideoCodecTypeH264,
            AVVideoWidthKey: @(w),
            AVVideoHeightKey: @(h),
            AVVideoScalingModeKey: AVVideoScalingModeResizeAspect,
            AVVideoCompressionPropertiesKey: @{
                AVVideoAverageBitRateKey: @(bitrate),
                AVVideoExpectedSourceFrameRateKey: @(fps),
                AVVideoMaxKeyFrameIntervalKey: @(MAX(1, (int)lround(fps))),
                AVVideoMaxKeyFrameIntervalDurationKey: @1.0,
                AVVideoAllowFrameReorderingKey: @NO,
                AVVideoProfileLevelKey: AVVideoProfileLevelH264HighAutoLevel,
            },
        };
        AVAssetWriterInput *wi = [AVAssetWriterInput assetWriterInputWithMediaType:AVMediaTypeVideo outputSettings:vs];
        wi.transform = vt.preferredTransform; // a portrait phone take stays portrait
        wi.expectsMediaDataInRealTime = NO;
        if (![wr canAddInput:wi]) return dup_str(@"cannot encode the proxy");
        [wr addInput:wi];
        if (![r startReading]) return dup_str(r.error.localizedDescription ?: @"cannot read this file");
        if (![wr startWriting]) { [r cancelReading]; return dup_str(wr.error.localizedDescription ?: @"cannot write the proxy"); }
        // frames keep their own times from zero, so a gap before the first frame stays a gap
        [wr startSessionAtSourceTime:kCMTimeZero];

        double dur = MAX(0.001, CMTimeGetSeconds(a.duration));
        BOOL cancelled = NO, failed = NO;
        long count = 0;
        for (;;) {
            while (!wi.isReadyForMoreMediaData && wr.status == AVAssetWriterStatusWriting) usleep(2000);
            if (wr.status != AVAssetWriterStatusWriting) { failed = YES; break; }
            CMSampleBufferRef sb = [ro copyNextSampleBuffer];
            if (!sb) break;
            double t = CMTimeGetSeconds(CMSampleBufferGetPresentationTimeStamp(sb));
            BOOL ok = [wi appendSampleBuffer:sb];
            CFRelease(sb);
            if (!ok) { failed = YES; break; }
            if (cb && ++count % 12 == 0 && cb(MIN(99.0, t / dur * 100.0), ud)) { cancelled = YES; break; }
        }
        if (cancelled || failed || r.status == AVAssetReaderStatusFailed) {
            NSString *why = cancelled ? @"cancelled" : (wr.error.localizedDescription ?: r.error.localizedDescription ?: @"proxy failed");
            [r cancelReading];
            [wr cancelWriting];
            [[NSFileManager defaultManager] removeItemAtURL:outURL error:nil];
            return dup_str(why);
        }
        [wi markAsFinished];
        [wr endSessionAtSourceTime:a.duration];
        dispatch_semaphore_t done = dispatch_semaphore_create(0);
        [wr finishWritingWithCompletionHandler:^{ dispatch_semaphore_signal(done); }];
        dispatch_semaphore_wait(done, DISPATCH_TIME_FOREVER);
        if (wr.status != AVAssetWriterStatusCompleted) {
            [[NSFileManager defaultManager] removeItemAtURL:outURL error:nil];
            return dup_str(wr.error.localizedDescription ?: @"proxy failed");
        }
        if (cb) cb(100.0, ud);
        return NULL;
    }
}

// Where a take's picture comes from: its 720p proxy while editing, if the plan names one.
static const char *video_path(NSDictionary *file) {
    id v = file[@"video"];
    return [([v isKindOfClass:[NSString class]] ? v : file[@"path"]) UTF8String];
}

static CMTime ms_time(double ms) { return CMTimeMake((int64_t)llround(ms), 1000); }

// Sets the output frame rate: exact (23.976 = 24000/1001) when given, whole frames otherwise.
static void set_rate(AVMutableVideoComposition *vc, NSDictionary *plan) {
    int num = [plan[@"fpsNum"] intValue], den = [plan[@"fpsDen"] intValue];
    if (num > 0 && den > 0) {
        vc.frameDuration = CMTimeMake(den, num);
    } else {
        vc.frameDuration = CMTimeMake(1, MAX(1, [plan[@"fps"] intValue]));
    }
}

// AVFoundation renders no frames past the end of the last video track, and empty edits at the end
// do not count, so a song that runs on after the last take would export with the picture cut short.
// Fill the tail with a hidden track: a moment of real footage stretched to the end. No instruction
// shows it, so the frames there are the instruction's black background.
static void pad_video(AVMutableComposition *comp, CMTime end, AVAssetTrack *filler) {
    if (!filler) return;
    CMTime tail = kCMTimeZero;
    for (AVMutableCompositionTrack *t in [comp tracksWithMediaType:AVMediaTypeVideo]) {
        if (CMTimeCompare(CMTimeRangeGetEnd(t.timeRange), tail) > 0) tail = CMTimeRangeGetEnd(t.timeRange);
    }
    if (CMTimeCompare(end, tail) <= 0) return;
    CMTime piece = CMTimeMinimum(CMTimeMake(1, 1), filler.timeRange.duration);
    if (CMTimeCompare(piece, kCMTimeZero) <= 0) return;
    AVMutableCompositionTrack *ft = [comp addMutableTrackWithMediaType:AVMediaTypeVideo preferredTrackID:kCMPersistentTrackID_Invalid];
    if (![ft insertTimeRange:CMTimeRangeMake(filler.timeRange.start, piece) ofTrack:filler atTime:tail error:nil]) return;
    [ft scaleTimeRange:CMTimeRangeMake(tail, piece) toDuration:CMTimeSubtract(end, tail)];
}

// The angle viewer: every camera at once, each fitted into its own cell of a grid, over the song.
// One instruction spans the whole song; a camera with no footage at a moment leaves its cell black.
static NSString *build_grid(NSDictionary *plan, AVMutableComposition **outComp, AVMutableVideoComposition **outVC) {
    NSArray *angles = plan[@"angles"], *video = plan[@"video"], *audio = plan[@"audio"];
    NSDictionary *grid = plan[@"grid"];
    double RW = [plan[@"width"] doubleValue], RH = [plan[@"height"] doubleValue];
    double outLen = [plan[@"outLen"] doubleValue];
    int cols = MAX(1, [grid[@"cols"] intValue]), rows = MAX(1, [grid[@"rows"] intValue]);
    if (angles.count == 0 || video.count == 0 || RW < 2 || RH < 2 || outLen <= 0) return @"no synced takes to show";
    AVMutableComposition *comp = [AVMutableComposition composition];
    NSMutableArray *layers = [NSMutableArray array];
    AVAssetTrack *filler = nil;
    double cw = RW / cols, ch = RH / rows, pad = 2.0;
    // one composition track per (cell, take): a group's cell reuses its takes' tracks across its cuts
    NSMutableDictionary<NSString *, AVMutableCompositionTrack *> *tracks = [NSMutableDictionary dictionary];
    for (NSDictionary *s in video) {
        int ai = [s[@"angle"] intValue];
        if (ai < 0 || ai >= (int)angles.count) continue;
        AVAssetTrack *src = [[open_asset(video_path(angles[ai])) tracksWithMediaType:AVMediaTypeVideo] firstObject];
        if (!src) continue;
        if (!filler) filler = src;
        int col = 0, row = 0;
        NSArray *cells = grid[@"cells"];
        if (s[@"cell"]) {
            // the cell is given (camera groups: one cell plays a group's own cut, so many takes)
            int k = [s[@"cell"] intValue];
            if (k >= 0 && k < (int)cells.count) { col = [cells[k][@"col"] intValue]; row = [cells[k][@"row"] intValue]; }
        } else {
            for (NSDictionary *c in cells) {
                if ([c[@"angle"] intValue] == ai) { col = [c[@"col"] intValue]; row = [c[@"row"] intValue]; }
            }
        }
        NSString *key = [NSString stringWithFormat:@"%d:%d", col + row * cols, ai];
        AVMutableCompositionTrack *ct = tracks[key];
        BOOL fresh = (ct == nil);
        if (fresh) ct = [comp addMutableTrackWithMediaType:AVMediaTypeVideo preferredTrackID:kCMPersistentTrackID_Invalid];
        if (![ct insertTimeRange:CMTimeRangeMake(ms_time([s[@"src"] doubleValue]), ms_time([s[@"len"] doubleValue])) ofTrack:src atTime:ms_time([s[@"out"] doubleValue]) error:nil]) {
            if (fresh) [comp removeTrack:ct];
            continue;
        }
        if (!fresh) continue;
        tracks[key] = ct;
        CGSize nat = src.naturalSize;
        CGAffineTransform t = src.preferredTransform;
        CGRect b = CGRectApplyAffineTransform(CGRectMake(0, 0, nat.width, nat.height), t);
        double bw = cw - 2.0 * pad, bh = ch - 2.0 * pad;
        double sc = MIN(bw / b.size.width, bh / b.size.height);
        double x0 = col * cw + pad + (bw - b.size.width * sc) / 2.0, y0 = row * ch + pad + (bh - b.size.height * sc) / 2.0;
        CGAffineTransform f = CGAffineTransformConcat(t, CGAffineTransformMakeTranslation(-b.origin.x, -b.origin.y));
        f = CGAffineTransformConcat(f, CGAffineTransformMakeScale(sc, sc));
        f = CGAffineTransformConcat(f, CGAffineTransformMakeTranslation(x0, y0));
        AVMutableVideoCompositionLayerInstruction *li = [AVMutableVideoCompositionLayerInstruction videoCompositionLayerInstructionWithAssetTrack:ct];
        [li setTransform:f atTime:kCMTimeZero];
        [layers addObject:li];
    }
    if (layers.count == 0) return @"no synced takes to show";
    AVMutableCompositionTrack *at = nil;
    for (NSDictionary *s in audio) {
        int ai = [s[@"angle"] intValue];
        if (ai < 0 || ai >= (int)angles.count) continue;
        AVAssetTrack *src = [[open_asset([angles[ai][@"path"] UTF8String]) tracksWithMediaType:AVMediaTypeAudio] firstObject];
        if (!src) continue;
        if (!at) at = [comp addMutableTrackWithMediaType:AVMediaTypeAudio preferredTrackID:kCMPersistentTrackID_Invalid];
        [at insertTimeRange:CMTimeRangeMake(ms_time([s[@"src"] doubleValue]), ms_time([s[@"len"] doubleValue])) ofTrack:src atTime:ms_time([s[@"out"] doubleValue]) error:nil];
    }
    pad_video(comp, ms_time(outLen), filler);
    AVMutableVideoCompositionInstruction *ins = [AVMutableVideoCompositionInstruction videoCompositionInstruction];
    ins.timeRange = CMTimeRangeMake(kCMTimeZero, ms_time(outLen));
    ins.layerInstructions = layers;
    ins.backgroundColor = [NSColor blackColor].CGColor;
    AVMutableVideoComposition *vc = [AVMutableVideoComposition videoComposition];
    vc.instructions = @[ins];
    vc.renderSize = CGSizeMake(RW, RH);
    set_rate(vc, plan);
    *outComp = comp;
    *outVC = vc;
    return nil;
}

// ---------------------------------------------------------------- transitions
//
// Drawn with AVFoundation's own layer ramps (opacity and crop), so the player and the exporter share
// one composition and need no custom compositor:
//   fade       the outgoing take on top, fading out over the incoming one (cross dissolve)
//   fadeblack  the outgoing take fades out to the background before the cut and the incoming one
//   fadewhite  fades in from it after the cut (black, or white for fadewhite)
//   wipeleft   the incoming take is revealed from the right edge, the edge travelling left
//   wiperight  the incoming take is revealed from the left edge, the edge travelling right

// Does this transition show both takes at once (so each needs footage across the cut)?
static BOOL overlaps(NSDictionary *x) {
    NSString *k = x[@"kind"];
    return ![k isEqualToString:@"fadeblack"] && ![k isEqualToString:@"fadewhite"];
}

static AVMutableVideoCompositionLayerInstruction *layer_at(AVMutableCompositionTrack *ct, NSValue *xf, CMTime at) {
    CGAffineTransform f = CGAffineTransformIdentity;
    [xf getValue:&f];
    AVMutableVideoCompositionLayerInstruction *li = [AVMutableVideoCompositionLayerInstruction videoCompositionLayerInstructionWithAssetTrack:ct];
    [li setTransform:f atTime:at];
    return li;
}

static AVMutableVideoCompositionInstruction *instruction(CMTime a, CMTime b, NSArray *layers, CGColorRef bg) {
    AVMutableVideoCompositionInstruction *ins = [AVMutableVideoCompositionInstruction videoCompositionInstruction];
    ins.timeRange = CMTimeRangeFromTimeToTime(a, b);
    ins.layerInstructions = layers;
    ins.backgroundColor = bg;
    return ins;
}

static NSString *add_transition(NSDictionary *x, NSDictionary<NSNumber *, AVMutableCompositionTrack *> *vtracks, NSDictionary<NSNumber *, NSValue *> *xforms, double RW, double RH, NSMutableArray *instructions) {
    NSString *kind = x[@"kind"];
    NSNumber *from = x[@"from"], *to = x[@"to"];
    AVMutableCompositionTrack *ft = vtracks[from], *tt = vtracks[to];
    if (!ft || !tt || !xforms[from] || !xforms[to]) return @"a transition names a camera that is not in the edit";
    double c = [x[@"out"] doubleValue], b = [x[@"before"] doubleValue], a = [x[@"after"] doubleValue];
    CMTime s = ms_time(c - b), m = ms_time(c), e = ms_time(c + a);
    CGColorRef black = [NSColor blackColor].CGColor;
    if (!overlaps(x)) {
        CGColorRef bg = [kind isEqualToString:@"fadewhite"] ? [NSColor whiteColor].CGColor : black;
        AVMutableVideoCompositionLayerInstruction *lo = layer_at(ft, xforms[from], s);
        [lo setOpacityRampFromStartOpacity:1.0 toEndOpacity:0.0 timeRange:CMTimeRangeFromTimeToTime(s, m)];
        AVMutableVideoCompositionLayerInstruction *lin = layer_at(tt, xforms[to], m);
        [lin setOpacityRampFromStartOpacity:0.0 toEndOpacity:1.0 timeRange:CMTimeRangeFromTimeToTime(m, e)];
        [instructions addObject:instruction(s, m, @[lo], bg)];
        [instructions addObject:instruction(m, e, @[lin], bg)];
        return nil;
    }
    CMTimeRange r = CMTimeRangeFromTimeToTime(s, e);
    AVMutableVideoCompositionLayerInstruction *lo = layer_at(ft, xforms[from], s), *lin = layer_at(tt, xforms[to], s);
    if ([kind isEqualToString:@"wipeleft"] || [kind isEqualToString:@"wiperight"]) {
        // the crop is in the take's own pixels (before its fit-to-frame transform): map the part of
        // the output being revealed back through the inverse transform
        BOOL left = [kind isEqualToString:@"wipeleft"];
        CGRect start = left ? CGRectMake(RW - 1.0, 0, 1.0, RH) : CGRectMake(0, 0, 1.0, RH);
        CGAffineTransform f = CGAffineTransformIdentity;
        [xforms[to] getValue:&f];
        CGAffineTransform inv = CGAffineTransformInvert(f);
        [lin setCropRectangleRampFromStartCropRectangle:CGRectApplyAffineTransform(start, inv) toEndCropRectangle:CGRectApplyAffineTransform(CGRectMake(0, 0, RW, RH), inv) timeRange:r];
        [instructions addObject:instruction(s, e, @[lin, lo], black)];
        return nil;
    }
    // fade (an unknown kind is drawn as a dissolve rather than failing the export)
    [lo setOpacityRampFromStartOpacity:1.0 toEndOpacity:0.0 timeRange:r];
    [instructions addObject:instruction(s, e, @[lo, lin], black)];
    return nil;
}

// Builds one composition out of every camera plus the sound, with a video instruction per shot that
// shows only that shot's camera, fitted into the output frame. Used by both the player and the exporter,
// so what you see is what you export.
static NSString *build_comp(NSDictionary *plan, AVMutableComposition **outComp, AVMutableVideoComposition **outVC) {
    if (plan[@"grid"]) return build_grid(plan, outComp, outVC);
    NSArray *angles = plan[@"angles"], *video = plan[@"video"], *audio = plan[@"audio"];
    double RW = [plan[@"width"] doubleValue], RH = [plan[@"height"] doubleValue];
    if (angles.count == 0 || video.count == 0 || RW < 2 || RH < 2) return @"nothing to play";
    AVMutableComposition *comp = [AVMutableComposition composition];
    NSMutableDictionary<NSNumber *, AVMutableCompositionTrack *> *vtracks = [NSMutableDictionary dictionary];
    NSMutableArray *instructions = [NSMutableArray array];
    AVAssetTrack *filler = nil;
    // Transitions (music projects) come fully resolved from the core: each is centred on a cut at
    // `out`; the outgoing take runs on `after` ms past it and the incoming one starts `before` ms
    // early. The core's clamps guarantee those extra pieces never collide on a take's track.
    NSArray *transitions = [plan[@"transitions"] isKindOfClass:[NSArray class]] ? plan[@"transitions"] : @[];
    NSArray *pieces = video;
    if (transitions.count) {
        NSMutableArray *all = [NSMutableArray arrayWithArray:video];
        for (NSDictionary *x in transitions) {
            if (!overlaps(x)) continue;
            double c = [x[@"out"] doubleValue], b = [x[@"before"] doubleValue], a = [x[@"after"] doubleValue];
            [all addObject:@{@"angle": x[@"from"], @"out": @(c), @"src": x[@"fromSrc"], @"len": @(a), @"ext": @YES}];
            [all addObject:@{@"angle": x[@"to"], @"out": @(c - b), @"src": x[@"toSrc"], @"len": @(b), @"ext": @YES}];
        }
        // each take's track is filled in time order, so every insert lands at or after its end
        [all sortWithOptions:NSSortStable usingComparator:^NSComparisonResult(NSDictionary *p1, NSDictionary *p2) {
            return [@([p1[@"out"] doubleValue]) compare:@([p2[@"out"] doubleValue])];
        }];
        pieces = all;
    }
    NSMutableDictionary<NSNumber *, NSValue *> *xforms = [NSMutableDictionary dictionary];
    for (NSDictionary *s in pieces) {
        int ai = [s[@"angle"] intValue];
        if (ai < 0 || ai >= (int)angles.count) continue;
        AVURLAsset *asset = open_asset(video_path(angles[ai]));
        AVAssetTrack *src = [[asset tracksWithMediaType:AVMediaTypeVideo] firstObject];
        if (!src) return [NSString stringWithFormat:@"camera %d cannot be read (moved or deleted?)", ai + 1];
        if (!filler) filler = src;
        AVMutableCompositionTrack *ct = vtracks[@(ai)];
        if (!ct) { ct = [comp addMutableTrackWithMediaType:AVMediaTypeVideo preferredTrackID:kCMPersistentTrackID_Invalid]; vtracks[@(ai)] = ct; }
        double out = [s[@"out"] doubleValue], srcMs = [s[@"src"] doubleValue], len = [s[@"len"] doubleValue];
        NSError *e = nil;
        if (![ct insertTimeRange:CMTimeRangeMake(ms_time(srcMs), ms_time(len)) ofTrack:src atTime:ms_time(out) error:&e])
            return e.localizedDescription ?: @"could not place a shot";

        CGSize nat = src.naturalSize;
        CGAffineTransform t = src.preferredTransform;
        CGRect b = CGRectApplyAffineTransform(CGRectMake(0, 0, nat.width, nat.height), t);
        double sc = MIN(RW / b.size.width, RH / b.size.height);
        CGAffineTransform f = CGAffineTransformConcat(t, CGAffineTransformMakeTranslation(-b.origin.x, -b.origin.y));
        f = CGAffineTransformConcat(f, CGAffineTransformMakeScale(sc, sc));
        f = CGAffineTransformConcat(f, CGAffineTransformMakeTranslation((RW - b.size.width * sc) / 2.0, (RH - b.size.height * sc) / 2.0));
        xforms[@(ai)] = [NSValue valueWithBytes:&f objCType:@encode(CGAffineTransform)];
        if (s[@"ext"]) continue; // a transition's extra footage: its instruction is added below
        // a transition at either end of this shot takes over that end
        double a0 = out, a1 = out + len;
        for (NSDictionary *x in transitions) {
            double c = [x[@"out"] doubleValue];
            if (llround(c) == llround(out)) a0 = c + [x[@"after"] doubleValue];
            if (llround(c) == llround(out + len)) a1 = c - [x[@"before"] doubleValue];
        }
        if (a1 <= a0) continue;
        AVMutableVideoCompositionLayerInstruction *li = [AVMutableVideoCompositionLayerInstruction videoCompositionLayerInstructionWithAssetTrack:ct];
        [li setTransform:f atTime:ms_time(a0)];
        AVMutableVideoCompositionInstruction *ins = [AVMutableVideoCompositionInstruction videoCompositionInstruction];
        ins.timeRange = CMTimeRangeMake(ms_time(a0), ms_time(a1 - a0));
        ins.layerInstructions = @[li];
        ins.backgroundColor = [NSColor blackColor].CGColor;
        [instructions addObject:ins];
    }
    for (NSDictionary *x in transitions) {
        NSString *err = add_transition(x, vtracks, xforms, RW, RH, instructions);
        if (err) return err;
    }
    AVMutableCompositionTrack *at = nil;
    for (NSDictionary *s in audio) {
        int ai = [s[@"angle"] intValue];
        if (ai < 0 || ai >= (int)angles.count) continue;
        AVAssetTrack *src = [[open_asset([angles[ai][@"path"] UTF8String]) tracksWithMediaType:AVMediaTypeAudio] firstObject];
        if (!src) continue;
        if (!at) at = [comp addMutableTrackWithMediaType:AVMediaTypeAudio preferredTrackID:kCMPersistentTrackID_Invalid];
        [at insertTimeRange:CMTimeRangeMake(ms_time([s[@"src"] doubleValue]), ms_time([s[@"len"] doubleValue])) ofTrack:src atTime:ms_time([s[@"out"] doubleValue]) error:nil];
    }
    // Instructions must cover the whole output with no gaps: where no camera has footage (a music
    // project's song plays on), show black.
    [instructions sortUsingComparator:^NSComparisonResult(AVMutableVideoCompositionInstruction *a, AVMutableVideoCompositionInstruction *b) {
        return CMTimeCompare(a.timeRange.start, b.timeRange.start);
    }];
    NSMutableArray *filled = [NSMutableArray array];
    CMTime cursor = kCMTimeZero;
    CMTime end = ms_time([plan[@"outLen"] doubleValue]);
    pad_video(comp, end, filler);
    for (AVMutableVideoCompositionInstruction *ins in instructions) {
        if (CMTimeCompare(ins.timeRange.start, cursor) > 0) {
            AVMutableVideoCompositionInstruction *black = [AVMutableVideoCompositionInstruction videoCompositionInstruction];
            black.timeRange = CMTimeRangeFromTimeToTime(cursor, ins.timeRange.start);
            black.layerInstructions = @[];
            black.backgroundColor = [NSColor blackColor].CGColor;
            [filled addObject:black];
        }
        [filled addObject:ins];
        cursor = CMTimeRangeGetEnd(ins.timeRange);
    }
    if (CMTimeCompare(end, cursor) > 0) {
        AVMutableVideoCompositionInstruction *black = [AVMutableVideoCompositionInstruction videoCompositionInstruction];
        black.timeRange = CMTimeRangeFromTimeToTime(cursor, end);
        black.layerInstructions = @[];
        black.backgroundColor = [NSColor blackColor].CGColor;
        [filled addObject:black];
    }
    AVMutableVideoComposition *vc = [AVMutableVideoComposition videoComposition];
    vc.instructions = filled;
    vc.renderSize = CGSizeMake(RW, RH);
    set_rate(vc, plan);
    *outComp = comp;
    *outVC = vc;
    return nil;
}

static NSDictionary *parse_plan(const char *json) {
    NSData *d = [[NSString stringWithUTF8String:json] dataUsingEncoding:NSUTF8StringEncoding];
    return d ? [NSJSONSerialization JSONObjectWithData:d options:0 error:nil] : nil;
}

// ---------------------------------------------------------------- export

char *ea_export(const char *plan_c, const char *out_c, const char *codec_c, ea_progress cb, void *ud) {
    @autoreleasepool {
        NSDictionary *plan = parse_plan(plan_c);
        if (!plan) return dup_str(@"bad export job");
        AVMutableComposition *comp = nil; AVMutableVideoComposition *vc = nil;
        NSString *err = build_comp(plan, &comp, &vc);
        if (err) return dup_str(err);
        BOOL hevc = strcmp(codec_c, "hevc") == 0;
        NSString *preset = hevc ? AVAssetExportPresetHEVCHighestQuality : AVAssetExportPresetHighestQuality;
        if (![[AVAssetExportSession exportPresetsCompatibleWithAsset:comp] containsObject:preset]) preset = AVAssetExportPresetHighestQuality;
        AVAssetExportSession *ex = [[AVAssetExportSession alloc] initWithAsset:comp presetName:preset];
        if (!ex) return dup_str(@"could not create an export session");
        NSURL *outURL = [NSURL fileURLWithPath:[NSString stringWithUTF8String:out_c]];
        [[NSFileManager defaultManager] removeItemAtURL:outURL error:nil];
        ex.outputURL = outURL;
        ex.outputFileType = AVFileTypeMPEG4;
        ex.videoComposition = vc;
        ex.shouldOptimizeForNetworkUse = YES;
        dispatch_semaphore_t done = dispatch_semaphore_create(0);
        [ex exportAsynchronouslyWithCompletionHandler:^{ dispatch_semaphore_signal(done); }];
        BOOL cancelled = NO;
        while (dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW, 80 * NSEC_PER_MSEC)) != 0) {
            if (cb && cb(ex.progress * 100.0, ud) && !cancelled) { cancelled = YES; [ex cancelExport]; }
        }
        if (ex.status == AVAssetExportSessionStatusCompleted) { if (cb) cb(100.0, ud); return NULL; }
        [[NSFileManager defaultManager] removeItemAtURL:outURL error:nil];
        if (cancelled || ex.status == AVAssetExportSessionStatusCancelled) return dup_str(@"cancelled");
        return dup_str(ex.error.localizedDescription ?: @"export failed");
    }
}

// ---------------------------------------------------------------- player

@interface EAPlayer : NSObject
@property (nonatomic) AVPlayer *player;
@property (nonatomic) AVPlayerItem *item;
@property (nonatomic) AVPlayerItemVideoOutput *out;
@property (nonatomic) CIContext *ci;
@property (nonatomic) CVPixelBufferRef last;
@property (nonatomic) BOOL stale;
@end

@implementation EAPlayer
- (void)dealloc { if (_last) CFRelease(_last); }
@end

void *ea_player_new(void) {
    @autoreleasepool {
        EAPlayer *p = [EAPlayer new];
        p.player = [AVPlayer new];
        p.player.actionAtItemEnd = AVPlayerActionAtItemEndPause;
        p.player.automaticallyWaitsToMinimizeStalling = NO;
        p.ci = [CIContext contextWithOptions:@{kCIContextUseSoftwareRenderer: @NO}];
        p.stale = YES;
        return (void *)CFBridgingRetain(p);
    }
}
void ea_player_free(void *h) { if (h) { EAPlayer *p = (EAPlayer *)CFBridgingRelease(h); [p.player pause]; } }

char *ea_player_set_plan(void *h, const char *plan_c, double seek_ms) {
    @autoreleasepool {
        EAPlayer *p = (__bridge EAPlayer *)h;
        NSDictionary *plan = parse_plan(plan_c);
        if (!plan) return dup_str(@"bad plan");
        AVMutableComposition *comp = nil; AVMutableVideoComposition *vc = nil;
        NSString *err = build_comp(plan, &comp, &vc);
        if (err) return dup_str(err);
        BOOL playing = p.player.rate != 0;
        AVPlayerItem *item = [AVPlayerItem playerItemWithAsset:comp];
        item.videoComposition = vc;
        AVPlayerItemVideoOutput *out = [[AVPlayerItemVideoOutput alloc] initWithPixelBufferAttributes:@{(id)kCVPixelBufferPixelFormatTypeKey: @(kCVPixelFormatType_32BGRA)}];
        [item addOutput:out];
        p.item = item;
        p.out = out;
        p.stale = YES;
        [p.player replaceCurrentItemWithPlayerItem:item];
        [p.player seekToTime:ms_time(seek_ms) toleranceBefore:kCMTimeZero toleranceAfter:kCMTimeZero];
        if (playing) [p.player play];
        return NULL;
    }
}

int ea_player_status(void *h) {
    EAPlayer *p = (__bridge EAPlayer *)h;
    if (!p.item) return 0;
    switch (p.item.status) { case AVPlayerItemStatusReadyToPlay: return 1; case AVPlayerItemStatusFailed: return -1; default: return 0; }
}
void ea_player_play(void *h) { [((__bridge EAPlayer *)h).player play]; }
void ea_player_pause(void *h) { [((__bridge EAPlayer *)h).player pause]; }
int ea_player_playing(void *h) { return ((__bridge EAPlayer *)h).player.rate != 0; }
void ea_player_seek(void *h, double ms) {
    EAPlayer *p = (__bridge EAPlayer *)h;
    p.stale = YES;
    [p.player seekToTime:ms_time(ms) toleranceBefore:kCMTimeZero toleranceAfter:kCMTimeZero];
}
double ea_player_time(void *h) {
    EAPlayer *p = (__bridge EAPlayer *)h;
    double s = CMTimeGetSeconds(p.player.currentTime);
    return isfinite(s) ? s * 1000.0 : 0;
}

int ea_player_frame(void *h, int ow, int oh, unsigned char *rgba, int force) {
    @autoreleasepool {
        EAPlayer *p = (__bridge EAPlayer *)h;
        if (!p.out) return 0;
        BOOL playing = p.player.rate != 0;
        CMTime t = playing ? [p.out itemTimeForHostTime:CACurrentMediaTime()] : p.player.currentTime;
        BOOL fresh = NO;
        if ([p.out hasNewPixelBufferForItemTime:t]) {
            CVPixelBufferRef pb = [p.out copyPixelBufferForItemTime:t itemTimeForDisplay:NULL];
            if (pb) { if (p.last) CFRelease(p.last); p.last = pb; fresh = YES; p.stale = NO; }
        }
        if (!p.last || (p.stale && !fresh) || (!fresh && !force)) return 0;
        CIImage *img = [CIImage imageWithCVPixelBuffer:p.last];
        CGRect ext = img.extent;
        img = [img imageByApplyingTransform:CGAffineTransformMakeScale(ow / ext.size.width, oh / ext.size.height)];
        static CGColorSpaceRef cs; static dispatch_once_t once;
        dispatch_once(&once, ^{ cs = CGColorSpaceCreateWithName(kCGColorSpaceSRGB); });
        [p.ci render:img toBitmap:rgba rowBytes:ow * 4 bounds:CGRectMake(0, 0, ow, oh) format:kCIFormatRGBA8 colorSpace:cs];
        return 1;
    }
}
