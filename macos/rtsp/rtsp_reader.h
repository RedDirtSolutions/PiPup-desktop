/* A small RTSP reader on top of FFmpeg: it receives packets, macOS decodes them.
 * All calls on one reader belong to one thread, except rtsp_cancel. */
#ifndef RTSP_READER_H
#define RTSP_READER_H
#include <stdint.h>

typedef struct rtsp_reader rtsp_reader;

enum rtsp_codec { RTSP_UNKNOWN, RTSP_H264, RTSP_HEVC, RTSP_AAC, RTSP_PCMU, RTSP_PCMA };
enum rtsp_result { RTSP_OK = 0, RTSP_FAILED = -1, RTSP_LOGIN_REFUSED = -2, RTSP_CANCELLED = -3, RTSP_ENDED = -4 };

typedef struct {
    enum rtsp_codec codec; /* RTSP_UNKNOWN when there is no such track */
    int sample_rate, channels;
    const uint8_t *setup;  /* codec setup data from the camera; may be empty */
    int setup_size;
} rtsp_track;

typedef struct {
    int is_video;
    const uint8_t *data; /* valid until the next rtsp_read or rtsp_close */
    int size;
    double seconds;      /* negative when the camera gave no time */
} rtsp_packet;

rtsp_reader *rtsp_create(void);
/* Prefers TCP and falls back to UDP. `audio` 0 leaves the sound at the camera. */
enum rtsp_result rtsp_open(rtsp_reader *reader, const char *url, int audio, int timeout_ms, char *error, int error_size);
rtsp_track rtsp_video(const rtsp_reader *reader);
rtsp_track rtsp_audio(const rtsp_reader *reader);
enum rtsp_result rtsp_read(rtsp_reader *reader, rtsp_packet *packet);
/* Makes a running open or read return RTSP_CANCELLED soon. Safe from any thread. */
void rtsp_cancel(rtsp_reader *reader);
void rtsp_close(rtsp_reader *reader);
#endif
