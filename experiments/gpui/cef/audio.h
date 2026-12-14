#pragma once

#include "include/cef_audio_handler.h"
#include "navigation.h"

#include <atomic>
#include <fcntl.h>
#include <sys/socket.h>
#include <unistd.h>

class Audio final : public CefAudioHandler {
    static constexpr int socket = 4;
    static constexpr int rate = 48000;
    static constexpr int frames_per_packet = rate / 100;
    struct Packet {
        int32_t document;
        float pcm[frames_per_packet][2];
    };
    std::atomic_int document_{0};
    std::atomic_bool muted_{false};
    std::atomic_bool playing_{false};

    static void report(int document, bool active) {
        if (!document)
            return;
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "audio");
        event->SetBool("playing", active);
        event->SetInt("document", document);
        SendEvent(event);
    }

    static void flush(int32_t id) {
        send(socket, &id, sizeof id, MSG_DONTWAIT | MSG_NOSIGNAL);
    }

    void set_playing(bool active) {
        if (playing_.exchange(active) != active)
            report(document_, active);
    }

  public:
    static CefRefPtr<Audio> inherit() {
        int type, domain;
        socklen_t size = sizeof type;
        if (fcntl(socket, F_GETFD) != 0 || fcntl(socket, F_SETFD, FD_CLOEXEC) != 0 ||
            getsockopt(socket, SOL_SOCKET, SO_DOMAIN, &domain, &size) != 0 || domain != AF_UNIX ||
            getsockopt(socket, SOL_SOCKET, SO_TYPE, &type, &size) != 0 || type != SOCK_SEQPACKET)
            return nullptr;
        const int buffer = 16 * sizeof(Packet);
        if (setsockopt(socket, SOL_SOCKET, SO_SNDBUF, &buffer, sizeof buffer) != 0)
            return nullptr;
        return new Audio;
    }

    void document(int next) {
        const int previous = document_.exchange(next);
        if (previous == next)
            return;
        if (previous) {
            flush(previous);
            auto event = CefDictionaryValue::Create();
            event->SetString("event", "playerclosed");
            event->SetInt("document", previous);
            SendEvent(event);
        }
        if (playing_)
            report(next, true);
    }

    bool playing() const { return playing_; }

    void mute(bool muted) {
        const int32_t id = document_;
        if (muted_.exchange(muted) != muted && muted && id)
            flush(id);
    }

    bool GetAudioParameters(CefRefPtr<CefBrowser>, CefAudioParameters &params) override {
        params.channel_layout = CEF_CHANNEL_LAYOUT_STEREO;
        params.sample_rate = rate;
        params.frames_per_buffer = frames_per_packet;
        return true;
    }

    void OnAudioStreamStarted(CefRefPtr<CefBrowser>, const CefAudioParameters &params, int channels) override {
        set_playing(channels == 2 && params.sample_rate == rate);
    }

    void OnAudioStreamPacket(CefRefPtr<CefBrowser>, const float **data, int frames, int64_t) override {
        Packet packet;
        packet.document = document_;
        if (!packet.document || !playing_ || muted_ || frames <= 0 || frames > frames_per_packet)
            return;
        for (int i = 0; i < frames; ++i) {
            packet.pcm[i][0] = data[0][i];
            packet.pcm[i][1] = data[1][i];
        }
        // SOCK_SEQPACKET drops a whole packet on backpressure, preserving stereo alignment.
        send(socket, &packet, sizeof packet.document + frames * sizeof packet.pcm[0], MSG_DONTWAIT | MSG_NOSIGNAL);
    }

    void OnAudioStreamStopped(CefRefPtr<CefBrowser>) override { set_playing(false); }

    void OnAudioStreamError(CefRefPtr<CefBrowser>, const CefString &) override { set_playing(false); }

    IMPLEMENT_REFCOUNTING(Audio);
};
