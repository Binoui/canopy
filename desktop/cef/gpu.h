#pragma once

#include "texture.h"

#include <GLES3/gl3.h>
#include <GLES2/gl2ext.h>
#include <bit>
#include <cerrno>
#include <chrono>
#include <cstring>
#include <fcntl.h>
#include <memory>
#include <poll.h>
#include <sys/socket.h>
#include <unistd.h>
#include <vector>

class FrameRequest {
    static constexpr int socket = 6;
    struct Layout {
        uint32_t stride, offset;
        uint64_t modifier;
    } layout_{};
    static_assert(sizeof(Layout) == 16 && std::endian::native == std::endian::little);
    int fd_ = -1;

  public:
    FrameRequest() = default;
    FrameRequest(const FrameRequest &) = delete;
    FrameRequest &operator=(const FrameRequest &) = delete;
    ~FrameRequest() {
        if (fd_ >= 0)
            close(fd_);
    }

    static bool Inherit() {
        const char *enabled = std::getenv("CANOPY_GPU");
        int domain, type;
        socklen_t size = sizeof domain;
        return getsockopt(socket, SOL_SOCKET, SO_DOMAIN, &domain, &size) == 0 && domain == AF_UNIX &&
               getsockopt(socket, SOL_SOCKET, SO_TYPE, &type, &size) == 0 && type == SOCK_SEQPACKET &&
               fcntl(socket, F_SETFD, FD_CLOEXEC) == 0 && enabled && !strcmp(enabled, "1");
    }

    bool Receive(int width) {
        using namespace std::chrono;
        const auto deadline = steady_clock::now() + seconds(2);
        pollfd input{socket, POLLIN, 0};
        for (;;) {
            auto remaining = ceil<milliseconds>(deadline - steady_clock::now()).count();
            if (remaining <= 0)
                return false;
            const int ready = poll(&input, 1, remaining);
            if (ready > 0)
                break;
            if (ready == 0 || errno != EINTR)
                return false;
        }
        iovec data{&layout_, sizeof layout_};
        // CMSG_SPACE has enough padding for a second fd on x86-64.
        alignas(cmsghdr) unsigned char control[CMSG_LEN(sizeof(int))]{};
        msghdr message{};
        message.msg_iov = &data;
        message.msg_iovlen = 1;
        message.msg_control = control;
        message.msg_controllen = sizeof control;
        const auto n = recvmsg(socket, &message, MSG_CMSG_CLOEXEC | MSG_DONTWAIT);
        if (n < 0)
            return false;
        if (auto *c = CMSG_FIRSTHDR(&message)) {
            if (c->cmsg_level != SOL_SOCKET || c->cmsg_type != SCM_RIGHTS || c->cmsg_len != CMSG_LEN(sizeof(int)))
                return false;
            memcpy(&fd_, CMSG_DATA(c), sizeof fd_);
        }
        if (n != sizeof layout_ || (message.msg_flags & (MSG_CTRUNC | MSG_TRUNC)))
            return false;
        return fd_ >= 0 ? layout_.stride >= uint32_t(width) * 4
                        : !layout_.stride && !layout_.offset && !layout_.modifier;
    }

    EGLImage Destination(EGLDisplay display, int width, int height) const {
        if (fd_ < 0 || layout_.modifier == DRM_FORMAT_MOD_INVALID)
            return EGL_NO_IMAGE;
        return DmaBuf{width, height, DRM_FORMAT_ARGB8888, fd_, layout_.offset, layout_.stride, layout_.modifier}
            .Import(display);
    }

    void Disconnect() const { shutdown(socket, SHUT_RDWR); }

    bool Reply(bool copied) const {
        return fputc(copied ? 1 : 0, stdout) != EOF && (!copied || !fflush(stdout));
    }
};

class GpuFrames {
    EGLDisplay display_ = EGL_NO_DISPLAY;
    EGLContext context_ = EGL_NO_CONTEXT;
    PFNGLEGLIMAGETARGETTEXTURE2DOESPROC bind_ = nullptr;

    class Target {
        GLuint texture_ = 0;
        GLuint framebuffer_ = 0;

        bool Attach() const {
            glBindFramebuffer(GL_FRAMEBUFFER, framebuffer_);
            glFramebufferTexture2D(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, texture_, 0);
            const auto status = glCheckFramebufferStatus(GL_FRAMEBUFFER);
            return glGetError() == GL_NO_ERROR && status == GL_FRAMEBUFFER_COMPLETE;
        }

      public:
        Target() {
            glGenTextures(1, &texture_);
            glGenFramebuffers(1, &framebuffer_);
        }
        Target(const Target &) = delete;
        Target &operator=(const Target &) = delete;
        ~Target() {
            glDeleteFramebuffers(1, &framebuffer_);
            glDeleteTextures(1, &texture_);
        }

        bool Import(const GpuFrames &gpu, EGLImage image) const {
            if (!image)
                return false;
            glBindTexture(GL_TEXTURE_2D, texture_);
            gpu.bind_(GL_TEXTURE_2D, image);
            eglDestroyImage(gpu.display_, image);
            return Attach();
        }

        bool Allocate(int width, int height) const {
            glBindTexture(GL_TEXTURE_2D, texture_);
            glTexStorage2D(GL_TEXTURE_2D, 1, GL_RGBA8, width, height);
            return Attach();
        }

        void BindForRead() const { glBindFramebuffer(GL_READ_FRAMEBUFFER, framebuffer_); }

        bool Blit(const Target &source, const cef_rect_t &rect, int width, int height) const {
            source.BindForRead();
            glBindFramebuffer(GL_DRAW_FRAMEBUFFER, framebuffer_);
            glBlitFramebuffer(rect.x, rect.y, rect.x + rect.width, rect.y + rect.height, 0, 0, width, height,
                              GL_COLOR_BUFFER_BIT, GL_NEAREST);
            // On NVIDIA, reimporting a scaled blit can show stale tiles unless we switch the read target.
            BindForRead();
            glFinish();
            return glGetError() == GL_NO_ERROR;
        }
    };

    bool Start() {
        display_ = eglGetPlatformDisplay(EGL_PLATFORM_WAYLAND_KHR, EGL_DEFAULT_DISPLAY, nullptr);
        if (!display_ || !eglInitialize(display_, nullptr, nullptr) || !eglBindAPI(EGL_OPENGL_ES_API))
            return false;
        const char *extensions = eglQueryString(display_, EGL_EXTENSIONS);
        if (!extensions || !strstr(extensions, "EGL_EXT_image_dma_buf_import_modifiers"))
            return false;
        EGLConfig config;
        EGLint count;
        const EGLint configs[] = {EGL_RENDERABLE_TYPE, EGL_OPENGL_ES3_BIT, EGL_SURFACE_TYPE, 0, EGL_NONE};
        if (!eglChooseConfig(display_, configs, &config, 1, &count) || !count)
            return false;
        const EGLint attrs[] = {EGL_CONTEXT_CLIENT_VERSION, 3, EGL_NONE};
        context_ = eglCreateContext(display_, config, EGL_NO_CONTEXT, attrs);
        if (!context_ || !eglMakeCurrent(display_, EGL_NO_SURFACE, EGL_NO_SURFACE, context_))
            return false;
        bind_ = reinterpret_cast<PFNGLEGLIMAGETARGETTEXTURE2DOESPROC>(
            eglGetProcAddress("glEGLImageTargetTexture2DOES"));
        return eglMakeCurrent(display_, EGL_NO_SURFACE, EGL_NO_SURFACE, EGL_NO_CONTEXT) && bind_;
    }

    static bool Readback(const FrameRequest &request, const Target &source, cef_rect_t rect, int width, int height) {
        Target scaled;
        if (rect.width == width && rect.height == height) {
            source.BindForRead();
        } else {
            if (!scaled.Allocate(width, height) || !scaled.Blit(source, rect, width, height))
                return false;
            rect.x = rect.y = 0;
        }
        std::vector<uint8_t> pixels(size_t(width) * height * 4);
        glReadPixels(rect.x, rect.y, width, height, GL_RGBA, GL_UNSIGNED_BYTE, pixels.data());
        glFinish();
        if (glGetError() != GL_NO_ERROR)
            return false;
        for (size_t i = 0; i < pixels.size(); i += 4)
            std::swap(pixels[i], pixels[i + 2]);
        return request.Reply(false) && fwrite(pixels.data(), pixels.size(), 1, stdout) == 1 && !fflush(stdout);
    }

  public:
    GpuFrames() = default;
    GpuFrames(const GpuFrames &) = delete;
    GpuFrames &operator=(const GpuFrames &) = delete;
    ~GpuFrames() {
        if (context_)
            eglDestroyContext(display_, context_);
        if (display_)
            eglTerminate(display_);
    }

    static std::unique_ptr<GpuFrames> Create() {
        auto gpu = std::make_unique<GpuFrames>();
        const char *wayland = std::getenv("WAYLAND_DISPLAY");
        if (!wayland || !*wayland || !gpu->Start()) {
            fprintf(stderr, "CEF GPU initialization failed (%#x), using software paint\n", eglGetError());
            return nullptr;
        }
        return gpu;
    }

    bool Paint(const CefAcceleratedPaintInfo &info, int width, int height) const {
        FrameRequest request;
        const bool offered = request.Receive(width);
        if (!offered)
            request.Disconnect();
        const auto size = info.extra.coded_size;
        auto rect = info.extra.content_rect;
        if (!rect.width || !rect.height)
            rect = info.extra.visible_rect;
        if (size.width <= 0 || size.height <= 0 || rect.x < 0 || rect.y < 0 || rect.width <= 0 || rect.height <= 0 ||
            rect.x > size.width - rect.width || rect.y > size.height - rect.height)
            return false;
        if (!eglMakeCurrent(display_, EGL_NO_SURFACE, EGL_NO_SURFACE, context_))
            return false;
        struct Release {
            EGLDisplay display;
            ~Release() { eglMakeCurrent(display, EGL_NO_SURFACE, EGL_NO_SURFACE, EGL_NO_CONTEXT); }
        } release{display_};
        Target source;
        if (!source.Import(*this, DmaBuf::ImportCef(display_, info)))
            return false;
        Target output;
        if (offered && output.Import(*this, request.Destination(display_, width, height)) &&
            output.Blit(source, rect, width, height))
            return request.Reply(true);
        return Readback(request, source, rect, width, height);
    }
};
