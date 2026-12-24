// The emulator core (Rust) as C: see ffi/src/lib.rs.
#pragma once
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

/// A console with its debugger and rewind. Use it from one thread at a time.
typedef struct StationSession StationSession;

#define STATION_HZ 33868800
#define STATION_CARD_SIZE 131072
#define STATION_THUMB_WIDTH 80
#define STATION_THUMB_HEIGHT 60

/// NULL if the BIOS isn't one, with why in `error` (free it with station_string_free).
StationSession *station_new(const uint8_t *bios, size_t length, char **error);
void station_free(StationSession *s);
void station_string_free(char *s);
void station_bytes_free(uint8_t *p, size_t length);

/// Runs for at most `cycles`: 0 it did, 1 a frame ended, 2 the debugger stopped it.
int32_t station_run(StationSession *s, uint64_t cycles);
uint64_t station_now(const StationSession *s);
/// The last whole frame, RGBA, until it next runs.
const uint32_t *station_frame(const StationSession *s, uint32_t *width, uint32_t *height, uint64_t *number);
double station_refresh_rate(const StationSession *s);
/// Takes the sound made since last time: 44.1 kHz, left and right. Says how many numbers.
size_t station_audio(StationSession *s, int16_t *out, size_t max);

/// Port 0 or 1; kind 0 none, 1 digital, 2 DualShock; sticks right X, right Y, left X, left Y.
void station_input(StationSession *s, uint32_t port, uint8_t kind, uint16_t buttons, const uint8_t *sticks);
/// The small motor in bits 0-7, the large in 8-15.
uint32_t station_rumble(const StationSession *s, uint32_t port);
/// 0 idle, 1 seeking, 2 reading, 3 playing, 4 open, 5 empty.
int32_t station_drive(const StationSession *s);

/// Everything else, as JSON: {"ok": …} or {"error": "…"}. With no session, the few that don't need one.
char *station_command(StationSession *s, const char *name, const char *arguments);
void station_peek(const StationSession *s, uint32_t address, uint8_t *out, size_t length);
bool station_poke(StationSession *s, uint32_t address, const uint8_t *data, size_t length);
/// All of video memory: 1024 x 512, RGBA.
void station_vram(const StationSession *s, uint32_t *out);
/// The same, as the console keeps it: 15-bit colour, or texels of 4 or 8 bits.
void station_vram_raw(const StationSession *s, uint16_t *out);

uint8_t *station_save_state(StationSession *s, size_t *length);
/// NULL if it worked, or why not.
char *station_load_state(StationSession *s, const uint8_t *data, size_t length);

/// No bytes takes the card out.
bool station_insert_card(StationSession *s, uint32_t slot, const uint8_t *data, size_t length);
/// Goes up whenever the card's written to.
uint64_t station_card_writes(const StationSession *s, uint32_t slot);
bool station_card(const StationSession *s, uint32_t slot, uint8_t *out);

/// A rewind snapshot's picture, and when it was.
uint64_t station_thumbnail(const StationSession *s, size_t index, uint32_t *out);
