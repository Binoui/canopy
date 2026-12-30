#pragma once

#include "navigation.h"
#include <cerrno>
#include <chrono>
#include <cstring>
#include <fcntl.h>
#include <memory>
#include <sys/mman.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <unistd.h>

class ScreenShare final : public CefBaseRefCounted {
    using Clock = std::chrono::steady_clock;
    static constexpr auto patience = std::chrono::seconds(10);
    static constexpr int socket = 8;
    static inline bool connected = false;

    struct Stream {
        int channel;
        void *pixels;
        size_t size;
        bool held = false;
        Clock::time_point deadline = Clock::now() + patience;

        Stream(int channel, void *pixels, size_t size) : channel(channel), pixels(pixels), size(size) {}
        Stream(const Stream &) = delete;
        Stream &operator=(const Stream &) = delete;
        ~Stream() {
            munmap(pixels, size);
            close(channel);
        }
    };

    struct Share {
        int id;
        int document;
        int receiver;
        CefRefPtr<CefFrame> frame;
        std::unique_ptr<Stream> stream;
    };
    std::unique_ptr<Share> share_;
    uint64_t reads_ = 0;

    static void send(const Share &share, const char *kind, const CefString &detail,
                     CefRefPtr<CefBinaryValue> bytes = nullptr) {
        if (!share.frame->IsValid())
            return;
        auto message = CefProcessMessage::Create("capture");
        auto data = message->GetArgumentList();
        data->SetInt(0, share.receiver);
        data->SetString(1, kind);
        data->SetString(2, detail);
        if (bytes)
            data->SetBinary(3, bytes);
        share.frame->SendProcessMessage(PID_RENDERER, message);
    }

    static std::unique_ptr<Stream> receive(int id) {
        for (;;) {
            uint32_t packet[3];
            iovec data{packet, sizeof packet};
            alignas(cmsghdr) char control[CMSG_SPACE(2 * sizeof(int))]{};
            msghdr message{};
            message.msg_iov = &data;
            message.msg_iovlen = 1;
            message.msg_control = control;
            message.msg_controllen = sizeof control;
            const auto size = recvmsg(socket, &message, MSG_DONTWAIT | MSG_CMSG_CLOEXEC);
            if (size < 0)
                return nullptr;
            int files[2] = {-1, -1};
            size_t count = 0;
            bool valid = size == sizeof packet && !(message.msg_flags & (MSG_TRUNC | MSG_CTRUNC));
            for (auto *header = CMSG_FIRSTHDR(&message); header; header = CMSG_NXTHDR(&message, header)) {
                if (header->cmsg_level != SOL_SOCKET || header->cmsg_type != SCM_RIGHTS) {
                    valid = false;
                    continue;
                }
                valid &= header->cmsg_len == CMSG_LEN(sizeof files);
                for (size_t i = 0; CMSG_LEN((i + 1) * sizeof(int)) <= header->cmsg_len; ++i) {
                    int fd;
                    memcpy(&fd, CMSG_DATA(header) + i * sizeof(int), sizeof fd);
                    if (count < 2)
                        files[count++] = fd;
                    else {
                        close(fd);
                        valid = false;
                    }
                }
            }
            if (!valid || count != 2) {
                for (int file : files)
                    if (file >= 0)
                        close(file);
                return nullptr;
            }
            const auto [owner, width, height] = packet;
            const size_t bytes = size_t(width) * height * 3 / 2;
            struct stat info{};
            void *pixels = MAP_FAILED;
            int type, domain;
            socklen_t length = sizeof type;
            const int seals = fcntl(files[1], F_GET_SEALS);
            constexpr int required = F_SEAL_GROW | F_SEAL_SHRINK;
            if (owner == uint32_t(id) && width >= 16 && width <= 1920 && width % 8 == 0 &&
                height >= 4 && height <= 1080 && height % 2 == 0 &&
                getsockopt(files[0], SOL_SOCKET, SO_DOMAIN, &domain, &length) == 0 && domain == AF_UNIX &&
                getsockopt(files[0], SOL_SOCKET, SO_TYPE, &type, &length) == 0 && type == SOCK_SEQPACKET &&
                (fcntl(files[1], F_GETFL) & O_ACCMODE) == O_RDONLY && seals >= 0 && (seals & required) == required &&
                fstat(files[1], &info) == 0 && S_ISREG(info.st_mode) && size_t(info.st_size) == bytes)
                pixels = mmap(nullptr, bytes, PROT_READ, MAP_SHARED, files[1], 0);
            close(files[1]);
            if (pixels != MAP_FAILED)
                return std::make_unique<Stream>(files[0], pixels, bytes);
            close(files[0]);
            if (owner == uint32_t(id))
                return nullptr;
        }
    }

    void schedule() {
        CefPostDelayedTask(TID_UI, base::BindOnce(&ScreenShare::read, CefRefPtr<ScreenShare>(this), reads_), 8);
    }

    void read(uint64_t turn) {
        if (turn != reads_ || !share_ || !share_->stream)
            return;
        auto &stream = *share_->stream;
        if (!share_->frame->IsValid() || Clock::now() >= stream.deadline)
            return end("NotReadableError", true);
        char signal;
        const auto size = recv(stream.channel, &signal, sizeof signal, MSG_DONTWAIT | MSG_TRUNC);
        if (size == 0 || (size < 0 && errno != EAGAIN && errno != EINTR))
            return end("NotReadableError", true);
        if (size > 0) {
            if (size != 1 || signal != 1 || stream.held)
                return end("NotReadableError", true);
            auto bytes = CefBinaryValue::Create(stream.pixels, stream.size);
            if (!bytes)
                return end("NotReadableError", true);
            stream.held = true;
            stream.deadline = Clock::now() + patience;
            send(*share_, "screen", "", bytes);
        }
        schedule();
    }

    void end(const CefString &error, bool failed = false) {
        auto share = std::exchange(share_, nullptr);
        if (!share)
            return;
        ++reads_;
        send(*share, "screen", error);
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "shareend");
        event->SetInt("document", share->document);
        event->SetInt("id", share->id);
        event->SetBool("failed", failed);
        SendEvent(event);
    }

  public:
    static void inherit() {
        int type, domain;
        socklen_t size = sizeof type;
        connected = fcntl(socket, F_GETFD) == 0 && fcntl(socket, F_SETFD, FD_CLOEXEC) == 0 &&
                    getsockopt(socket, SOL_SOCKET, SO_DOMAIN, &domain, &size) == 0 && domain == AF_UNIX &&
                    getsockopt(socket, SOL_SOCKET, SO_TYPE, &type, &size) == 0 && type == SOCK_DGRAM;
    }

    void request(CefRefPtr<CefFrame> frame, int document, const std::string &site, int receiver,
                 const CefString &limits, bool allowed) {
        if (!allowed || receiver <= 0 || share_ || limits.length() > 1024)
            return send({0, document, receiver, frame, nullptr}, "screen", "NotAllowedError");
        if (!connected)
            return send({0, document, receiver, frame, nullptr}, "screen", "NotReadableError");
        static int next_id = 0;
        share_ = std::make_unique<Share>(++next_id, document, receiver, frame, nullptr);
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "share");
        event->SetInt("document", document);
        event->SetString("origin", site);
        event->SetInt("id", share_->id);
        event->SetString("limits", limits);
        SendEvent(event);
    }

    void reply(int document, int id, std::string_view input) {
        if (!share_ || share_->id != id || share_->document != document)
            return;
        constexpr std::string_view start = "start ";
        if (!input.starts_with(start))
            return end(input == "NotReadableError" ? "NotReadableError" : "NotAllowedError");
        if (share_->stream)
            return;
        share_->stream = receive(id);
        if (!share_->stream)
            return end("NotReadableError", true);
        input.remove_prefix(start.size());
        send(*share_, "format", std::string(input));
        schedule();
    }

    void control(CefRefPtr<CefFrame> frame, int receiver, bool stop) {
        if (!share_ || share_->receiver != receiver ||
            share_->frame->GetIdentifier() != frame->GetIdentifier())
            return;
        if (stop)
            return end("AbortError");
        auto stream = share_->stream.get();
        if (!stream || !stream->held)
            return;
        if (Clock::now() >= stream->deadline)
            return end("NotReadableError", true);
        stream->held = false;
        stream->deadline = Clock::now() + patience;
        const char ready = 1;
        if (::send(stream->channel, &ready, sizeof ready, MSG_NOSIGNAL | MSG_DONTWAIT) != sizeof ready)
            end("NotReadableError", true);
    }

    bool pending() const { return share_ && !share_->stream; }

    void cancel() {
        if (pending())
            end("NotAllowedError");
    }

    void stop() { end("AbortError"); }

    IMPLEMENT_REFCOUNTING(ScreenShare);
};
