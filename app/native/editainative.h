// EditAI native media layer (AVFoundation / Core Image). A thin C ABI the Rust side calls;
// everything heavy runs on Apple's hardware decoders and encoders.
#ifndef EDITAINATIVE_H
#define EDITAINATIVE_H
#include <stddef.h>

// Called with 0..100; return non-zero to cancel.
typedef int (*ea_progress)(double pct, void *ud);

// JSON: {"durationMs","width","height","fps","hasAudio"} or {"error":"..."}.
char *ea_probe(const char *path);

// Mono 16 kHz float32 PCM. NULL on failure with *err set. Free with ea_free.
float *ea_decode_audio(const char *path, size_t *n_samples, ea_progress cb, void *ud, char **err);

// JPEG stills every step_ms (named <index>.jpg) into out_dir, out_h pixels tall. NULL on success, else an error string.
char *ea_thumbs(const char *path, int step_ms, int out_h, const char *out_dir, ea_progress cb, void *ud);

// Render the edit described by `plan` (JSON, see plan.rs) to an MP4. NULL on success, else an error string.
char *ea_proxy(const char *path, const char *out_path, ea_progress cb, void *ud);
char *ea_export(const char *plan, const char *out_path, const char *codec, ea_progress cb, void *ud);

void ea_trim_edit_menu(void);

// ---- preview player: one AVPlayer playing the composition (all cameras, cut as the edit says)
void *ea_player_new(void);
void ea_player_free(void *p);
// Replace the edit being played. Keeps the playing state and seeks to seek_ms. NULL on success, else an error string.
char *ea_player_set_plan(void *p, const char *plan, double seek_ms);
// 0 = loading, 1 = ready, -1 = failed
int ea_player_status(void *p);
void ea_player_play(void *p);
void ea_player_pause(void *p);
int ea_player_playing(void *p);
void ea_player_seek(void *p, double ms);
double ea_player_time(void *p);
// Current frame scaled to out_w x out_h RGBA. Returns 1 when `rgba` holds a frame to show.
int ea_player_frame(void *p, int out_w, int out_h, unsigned char *rgba, int force);

void ea_free(void *p);
#endif
