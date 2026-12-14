#pragma once

#include "navigation.h"
#include <chrono>
#include <fcntl.h>
#include <map>
#include <sys/socket.h>
#include <unistd.h>
#include <vector>

class Capture final : public CefBaseRefCounted {
    using Clock = std::chrono::steady_clock;
    static constexpr uint32_t camera = CEF_PERMISSION_TYPE_CAMERA_STREAM;
    static constexpr uint32_t mic = CEF_PERMISSION_TYPE_MIC_STREAM;
    static constexpr size_t max_video_bytes = 1280 * 720 * 3 / 2;
    static constexpr size_t max_audio_bytes = 960 * 2 * sizeof(int16_t);
    static inline int socket = -1;
    static constexpr auto timeout = std::chrono::seconds(6);

    struct Track {
        CefRefPtr<Capture> owner;
        int id;
        int receiver;
        CefRefPtr<CefFrame> frame;
        std::string site;
        unsigned in_flight = 0;
        Clock::time_point deadline = Clock::now() + timeout;
    };
    static inline std::map<uint32_t, Track> active_;
    static inline std::vector<uint8_t> packet_;
    static inline bool scheduled_ = false;

    static void send(CefRefPtr<CefFrame> frame, int receiver, uint32_t kind, const char *error,
                     CefRefPtr<CefBinaryValue> bytes = nullptr) {
        if (!frame->IsValid())
            return;
        auto message = CefProcessMessage::Create("capture");
        auto data = message->GetArgumentList();
        data->SetInt(0, receiver);
        data->SetString(1, kind == camera ? "video" : "audio");
        data->SetString(2, error);
        if (bytes)
            data->SetBinary(3, bytes);
        frame->SendProcessMessage(PID_RENDERER, message);
    }

    static void end(uint32_t kind, const char *error) {
        auto it = active_.find(kind);
        if (it == active_.end())
            return;
        const auto &track = it->second;
        send(track.frame, track.receiver, kind, error);
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "captureend");
        event->SetInt("id", track.id);
        event->SetString("kind", kind == camera ? "camera" : "microphone");
        event->SetBool("failed", std::string_view(error) == "NotReadableError");
        SendEvent(event);
        active_.erase(it);
    }

    static void read() {
        scheduled_ = false;
        if (active_.empty())
            return;
        packet_.resize(5 + max_video_bytes);
        for (int i = 0; i < 12; ++i) {
            const auto size = recv(socket, packet_.data(), packet_.size(), MSG_DONTWAIT | MSG_TRUNC);
            if (size < 5)
                break;
            int id;
            memcpy(&id, packet_.data(), sizeof id);
            if (packet_[4] != 'V' && packet_[4] != 'A')
                continue;
            const auto kind = packet_[4] == 'V' ? camera : mic;
            auto it = active_.find(kind);
            if (it == active_.end() || it->second.id != id)
                continue;
            auto &track = it->second;
            if (size == 5 || size_t(size) > 5 + (kind == camera ? max_video_bytes : max_audio_bytes)) {
                end(kind, "NotReadableError");
                continue;
            }
            // Allow 120 ms of microphone data while the renderer processes earlier packets.
            const unsigned limit = kind == mic ? 6 : 1;
            if (track.in_flight < limit) {
                ++track.in_flight;
                track.deadline = Clock::now() + timeout;
                send(track.frame, track.receiver, kind, "",
                     CefBinaryValue::Create(packet_.data() + 5, size - 5));
            }
        }
        for (auto kind : {camera, mic}) {
            auto it = active_.find(kind);
            if (it != active_.end() && (Clock::now() > it->second.deadline || !it->second.frame->IsValid()))
                end(kind, "NotReadableError");
        }
        if (!active_.empty()) {
            scheduled_ = true;
            CefPostDelayedTask(TID_UI, base::BindOnce(&Capture::read), 8);
        }
    }

  public:
    static void inherit() {
        constexpr int fd = 5;
        int type, domain;
        socklen_t size = sizeof type;
        if (fcntl(fd, F_GETFD) == 0 && fcntl(fd, F_SETFD, FD_CLOEXEC) == 0 &&
            getsockopt(fd, SOL_SOCKET, SO_DOMAIN, &domain, &size) == 0 && domain == AF_UNIX &&
            getsockopt(fd, SOL_SOCKET, SO_TYPE, &type, &size) == 0 && type == SOCK_DGRAM)
            socket = fd;
    }

    static void enumerate(int document, const std::string &site, int receiver) {
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "capturedevices");
        event->SetInt("document", document);
        event->SetString("origin", site);
        event->SetInt("id", receiver);
        SendEvent(event);
    }

    static void devices(CefRefPtr<CefBrowser> browser, int document, const std::string &site,
                        std::string_view input) {
        const auto key = std::to_string(document) + " " + site + " ";
        if (!document || site.empty() || !input.starts_with(key))
            return;
        input.remove_prefix(key.size());
        int receiver;
        const auto end = input.data() + input.size();
        auto [space, ec] = std::from_chars(input.data(), end, receiver);
        if (ec != std::errc{} || space == end || *space != ' ' || receiver <= 0)
            return;
        auto message = CefProcessMessage::Create("capture");
        auto data = message->GetArgumentList();
        data->SetInt(0, receiver);
        data->SetString(1, "devices");
        data->SetString(2, std::string(space + 1, end));
        browser->GetMainFrame()->SendProcessMessage(PID_RENDERER, message);
    }

    bool available(CefRefPtr<CefFrame> frame, int receiver, uint32_t mask) const {
        if (socket != -1 && (!(mask & camera) || !active_.contains(camera)) &&
            (!(mask & mic) || !active_.contains(mic)))
            return true;
        send(frame, receiver, mask & camera ? camera : mic, "NotReadableError");
        return false;
    }

    void answer(CefRefPtr<CefFrame> frame, const std::string &site, int receiver, int id, uint32_t mask,
                bool allowed) {
        if (!allowed) {
            send(frame, receiver, mask & camera ? camera : mic, "NotAllowedError");
            return;
        }
        if (!available(frame, receiver, mask))
            return;
        for (auto kind : {camera, mic}) {
            if (mask & kind)
                active_.emplace(kind, Track{this, id, receiver, frame, site});
        }
        if (!scheduled_)
            read();
    }

    void control(CefRefPtr<CefFrame> frame, int receiver, bool video, bool stop) {
        auto kind = video ? camera : mic;
        auto it = active_.find(kind);
        if (it == active_.end() || it->second.owner != this || it->second.receiver != receiver ||
            it->second.frame->GetIdentifier() != frame->GetIdentifier())
            return;
        if (stop)
            end(kind, "AbortError");
        else if (it->second.in_flight)
            --it->second.in_flight;
    }

    void stop(int id = 0) {
        for (auto kind : {camera, mic}) {
            auto it = active_.find(kind);
            if (it != active_.end() && it->second.owner == this && (!id || id == it->second.id))
                end(kind, id ? "NotReadableError" : "AbortError");
        }
    }

    void revoke(const std::string &site, uint32_t kind) {
        auto it = active_.find(kind);
        if (it != active_.end() && it->second.owner == this && it->second.site == site)
            end(kind, "NotAllowedError");
    }

    IMPLEMENT_REFCOUNTING(Capture);
};
