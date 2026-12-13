#pragma once

#include "include/cef_render_handler.h"

#include <EGL/egl.h>
#include <EGL/eglext.h>
#include <libdrm/drm_fourcc.h>
#include <cstdio>
#include <cstdlib>

// Linux diagnostic only. CEF can recycle the buffer when OnAcceleratedPaint returns.
class TextureCheck {
  public:
    void Inspect(const CefAcceleratedPaintInfo &info) {
        const auto &plane = info.planes[0];
        const auto &size = info.extra.coded_size;
        if (++received == 1) {
            fprintf(stderr, "CEF texture %dx%d format=%d planes=%d stride=%u modifier=%#lx\n", size.width,
                    size.height, info.format, info.plane_count, plane.stride, info.modifier);
            display_ = std::getenv("WAYLAND_DISPLAY")
                           ? eglGetPlatformDisplay(EGL_PLATFORM_WAYLAND_KHR, EGL_DEFAULT_DISPLAY, nullptr)
                           : eglGetDisplay(EGL_DEFAULT_DISPLAY);
            if (!eglInitialize(display_, nullptr, nullptr)) {
                fprintf(stderr, "EGL initialization failed (%#x)\n", eglGetError());
                display_ = EGL_NO_DISPLAY;
            }
        }
        if (!display_ || info.plane_count != 1 || plane.fd < 0)
            return;
        if (info.format != CEF_COLOR_TYPE_BGRA_8888 && info.format != CEF_COLOR_TYPE_RGBA_8888)
            return;
        const EGLAttrib format =
            info.format == CEF_COLOR_TYPE_BGRA_8888 ? DRM_FORMAT_ARGB8888 : DRM_FORMAT_ABGR8888;
        // clang-format off
        const EGLAttrib attrs[] = {
            EGL_WIDTH, size.width, EGL_HEIGHT, size.height, EGL_LINUX_DRM_FOURCC_EXT, format,
            EGL_DMA_BUF_PLANE0_FD_EXT, plane.fd, EGL_DMA_BUF_PLANE0_OFFSET_EXT, EGLAttrib(plane.offset),
            EGL_DMA_BUF_PLANE0_PITCH_EXT, plane.stride,
            EGL_DMA_BUF_PLANE0_MODIFIER_LO_EXT, EGLAttrib(uint32_t(info.modifier)),
            EGL_DMA_BUF_PLANE0_MODIFIER_HI_EXT, EGLAttrib(info.modifier >> 32), EGL_NONE
        };
        // clang-format on
        auto image = eglCreateImage(display_, EGL_NO_CONTEXT, EGL_LINUX_DMA_BUF_EXT, nullptr, attrs);
        if (image) {
            ++imported;
            eglDestroyImage(display_, image);
        } else if (received == 1) {
            fprintf(stderr, "EGL DMA-BUF import failed (%#x)\n", eglGetError());
        }
    }

    ~TextureCheck() {
        if (display_)
            eglTerminate(display_);
    }

    int received = 0;
    int imported = 0;

  private:
    EGLDisplay display_ = EGL_NO_DISPLAY;
};
