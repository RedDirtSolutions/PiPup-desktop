#include "rtsp_reader.h"
#include <libavformat/avformat.h>
#include <stdatomic.h>
#include <stdlib.h>
#include <string.h>

#define EXPORT __attribute__((visibility("default")))

struct rtsp_reader {
    AVFormatContext *format;
    AVPacket *packet;
    int video, audio;
    atomic_int cancelled;
};

static int interrupted(void *opaque) { return atomic_load(&((rtsp_reader *)opaque)->cancelled); }

static enum rtsp_codec codec_of(enum AVCodecID id) {
    switch (id) {
    case AV_CODEC_ID_H264: return RTSP_H264;
    case AV_CODEC_ID_HEVC: return RTSP_HEVC;
    case AV_CODEC_ID_AAC: return RTSP_AAC;
    case AV_CODEC_ID_PCM_MULAW: return RTSP_PCMU;
    case AV_CODEC_ID_PCM_ALAW: return RTSP_PCMA;
    default: return RTSP_UNKNOWN;
    }
}

static enum rtsp_result result_of(rtsp_reader *r, int code) {
    if (atomic_load(&r->cancelled)) return RTSP_CANCELLED;
    if (code == AVERROR_HTTP_UNAUTHORIZED || code == AVERROR_HTTP_FORBIDDEN) return RTSP_LOGIN_REFUSED;
    return code == AVERROR_EOF ? RTSP_ENDED : RTSP_FAILED;
}

EXPORT rtsp_reader *rtsp_create(void) {
    av_log_set_level(AV_LOG_QUIET); /* its messages contain camera passwords */
    rtsp_reader *r = calloc(1, sizeof *r);
    if (r) r->video = r->audio = -1;
    return r;
}

EXPORT enum rtsp_result rtsp_open(rtsp_reader *r, const char *url, int audio, int timeout_ms, char *error, int error_size) {
    AVDictionary *options = NULL;
    int code = AVERROR(ENOMEM);
    r->packet = av_packet_alloc();
    r->format = avformat_alloc_context();
    if (!r->packet || !r->format) goto failed;
    r->format->interrupt_callback = (AVIOInterruptCB){interrupted, r};
    r->format->flags |= AVFMT_FLAG_NOBUFFER;
    av_dict_set(&options, "rtsp_flags", "prefer_tcp", 0);
    av_dict_set(&options, "allowed_media_types", audio ? "video+audio" : "video", 0);
    av_dict_set_int(&options, "timeout", (int64_t)timeout_ms * 1000, 0);
    code = avformat_open_input(&r->format, url, av_find_input_format("rtsp"), &options);
    av_dict_free(&options);
    if (code < 0) goto failed;
    for (unsigned i = 0; i < r->format->nb_streams; i++) {
        AVCodecParameters *p = r->format->streams[i]->codecpar;
        int usable = codec_of(p->codec_id) != RTSP_UNKNOWN;
        if (usable && p->codec_type == AVMEDIA_TYPE_VIDEO && r->video < 0) r->video = (int)i;
        else if (usable && p->codec_type == AVMEDIA_TYPE_AUDIO && r->audio < 0) r->audio = (int)i;
        else r->format->streams[i]->discard = AVDISCARD_ALL;
    }
    if (r->video >= 0) return RTSP_OK;
    if (error && error_size > 0) strlcpy(error, "no H.264 or H.265 video", (size_t)error_size);
    return RTSP_FAILED;
failed:
    if (error && error_size > 0) av_strerror(code, error, (size_t)error_size);
    return result_of(r, code);
}

static rtsp_track track(const rtsp_reader *r, int index) {
    rtsp_track t = {0};
    if (index < 0 || !r->format) return t;
    const AVCodecParameters *p = r->format->streams[index]->codecpar;
    t.codec = codec_of(p->codec_id);
    t.sample_rate = p->sample_rate;
    t.channels = p->ch_layout.nb_channels;
    t.setup = p->extradata;
    t.setup_size = p->extradata_size;
    return t;
}

EXPORT rtsp_track rtsp_video(const rtsp_reader *r) { return track(r, r->video); }
EXPORT rtsp_track rtsp_audio(const rtsp_reader *r) { return track(r, r->audio); }

EXPORT enum rtsp_result rtsp_read(rtsp_reader *r, rtsp_packet *out) {
    for (;;) {
        av_packet_unref(r->packet);
        /* FFmpeg only looks at the callback while it waits, not while data keeps coming */
        if (atomic_load(&r->cancelled)) return RTSP_CANCELLED;
        int code = av_read_frame(r->format, r->packet);
        if (code == AVERROR(EAGAIN)) continue;
        if (code < 0) return result_of(r, code);
        int index = r->packet->stream_index;
        if (index != r->video && index != r->audio) continue;
        int64_t time = r->packet->pts != AV_NOPTS_VALUE ? r->packet->pts : r->packet->dts;
        out->is_video = index == r->video;
        out->data = r->packet->data;
        out->size = r->packet->size;
        out->seconds = time == AV_NOPTS_VALUE ? -1 : (double)time * av_q2d(r->format->streams[index]->time_base);
        return RTSP_OK;
    }
}

EXPORT void rtsp_cancel(rtsp_reader *r) { atomic_store(&r->cancelled, 1); }

EXPORT void rtsp_close(rtsp_reader *r) {
    if (!r) return;
    atomic_store(&r->cancelled, 0); /* let the goodbye to the camera through */
    avformat_close_input(&r->format);
    av_packet_free(&r->packet);
    free(r);
}
