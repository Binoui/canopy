// The helper owns every WPE object. Its only output on stdout is framed BGRA.
#include <epoxy/egl.h>
#include <epoxy/gl.h>
#include <stdio.h>
#include <stdlib.h>
#include <wpe/headless/wpe-headless.h>
#include <wpe/webkit.h>

static GMainLoop *loop;
static WPEView *view;
static WebKitWebView *web;
static WPEToplevel *top;
static EGLDisplay display;
static EGLContext context;
static guint8 *pixels;

// NVIDIA's non-linear DMA-BUFs need EGL import. Mapping them with GBM can fail.
// This intentionally measures a readback, not a zero-copy GPUI texture.
static const guint8 *read_gpu(WPEBuffer *buffer, int width, int height) {
    g_autoptr(GError) error = NULL;
    if (!context) {
        display = wpe_display_get_egl_display(wpe_view_get_display(view), &error);
        if (!display)
            g_error("EGL display: %s", error->message);
        eglBindAPI(EGL_OPENGL_ES_API);
        EGLint attrs[] = {EGL_CONTEXT_CLIENT_VERSION, 3, EGL_NONE};
        context = eglCreateContext(display, EGL_NO_CONFIG_KHR, EGL_NO_CONTEXT, attrs);
        if (!context)
            g_error("EGL context: %#x", eglGetError());
    }
    if (!eglMakeCurrent(display, EGL_NO_SURFACE, EGL_NO_SURFACE, context))
        g_error("eglMakeCurrent: %#x", eglGetError());
    if (!pixels)
        g_printerr("WPE DMA-BUF via EGL, %s\n", glGetString(GL_RENDERER));
    EGLImage image = wpe_buffer_import_to_egl_image(buffer, &error);
    if (!image)
        g_error("EGL import: %s", error->message);
    GLuint texture, fb;
    glGenTextures(1, &texture);
    glBindTexture(GL_TEXTURE_2D, texture);
    glEGLImageTargetTexture2DOES(GL_TEXTURE_2D, image);
    glGenFramebuffers(1, &fb);
    glBindFramebuffer(GL_FRAMEBUFFER, fb);
    glFramebufferTexture2D(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, texture, 0);
    if (glCheckFramebufferStatus(GL_FRAMEBUFFER) != GL_FRAMEBUFFER_COMPLETE)
        g_error("DMA-BUF is not framebuffer readable");
    pixels = g_realloc_n(pixels, width * height, 4);
    gboolean bgra = epoxy_has_gl_extension("GL_EXT_read_format_bgra");
    glReadPixels(0, 0, width, height, bgra ? GL_BGRA_EXT : GL_RGBA, GL_UNSIGNED_BYTE, pixels);
    GLenum status = glGetError();
    if (status != GL_NO_ERROR)
        g_error("DMA-BUF readback: %#x", status);
    if (!bgra) {
        for (int i = 0; i < width * height * 4; i += 4) {
            guint8 red = pixels[i];
            pixels[i] = pixels[i + 2];
            pixels[i + 2] = red;
        }
    }
    glDeleteFramebuffers(1, &fb);
    glDeleteTextures(1, &texture);
    eglMakeCurrent(display, EGL_NO_SURFACE, EGL_NO_SURFACE, EGL_NO_CONTEXT);
    return pixels;
}

static void frame(WPEView *sender, WPEBuffer *buffer, gpointer data) {
    int w = wpe_buffer_get_width(buffer), h = wpe_buffer_get_height(buffer);
    if (w < 1 || h < 1 || w > 3840 || h > 2160)
        g_error("Unexpected frame size %dx%d", w, h);
    guint64 stamp = GUINT64_TO_LE(g_get_real_time());
    gint64 start = g_get_monotonic_time();
    gboolean dma = WPE_IS_BUFFER_DMA_BUF(buffer);
    const guint8 *bytes;
    if (dma)
        bytes = read_gpu(buffer, w, h);
    else {
        g_autoptr(GError) error = NULL;
        GBytes *shm = wpe_buffer_import_to_pixels(buffer, &error);
        if (!shm || g_bytes_get_size(shm) != (gsize)w * h * 4)
            g_error("SHM import: %s", error ? error->message : "invalid frame size");
        bytes = g_bytes_get_data(shm, NULL);
    }
    guint32 elapsed = g_get_monotonic_time() - start;
    guint32 header[] = {GUINT32_TO_LE(w), GUINT32_TO_LE(h), GUINT32_TO_LE(dma), GUINT32_TO_LE(elapsed)};
    if (fwrite(header, sizeof header, 1, stdout) != 1 || fwrite(&stamp, sizeof stamp, 1, stdout) != 1 ||
        fwrite(bytes, w * h * 4, 1, stdout) != 1 || fflush(stdout))
        g_main_loop_quit(loop);
}

static gboolean input(GIOChannel *in, GIOCondition condition, gpointer data) {
    g_autofree char *line = NULL;
    if (g_io_channel_read_line(in, &line, NULL, NULL, NULL) != G_IO_STATUS_NORMAL) {
        g_main_loop_quit(loop);
        return G_SOURCE_REMOVE;
    }
    int w, h, section;
    double x, y, delta;
    guint32 now = g_get_monotonic_time() / 1000;
    if (sscanf(line, "resize %d %d", &w, &h) == 2 && w > 0 && h > 0 && w <= 3840 && h <= 2160) {
        wpe_toplevel_resized(top, w, h);
        wpe_view_resized(view, w, h);
    } else if (sscanf(line, "scroll %lf %lf %lf", &x, &y, &delta) == 3) {
        // WPE 2.54 turns a precise touchpad delta of 40 into 100 CSS pixels
        // in this fixture. The shell sends logical pixels.
        g_autoptr(WPEEvent) event =
            wpe_event_scroll_new(view, WPE_INPUT_SOURCE_TOUCHPAD, now, 0, 0, delta / 2.5, TRUE, FALSE, x, y);
        wpe_view_event(view, event);
    } else if (sscanf(line, "click %lf %lf", &x, &y) == 2) {
        g_autoptr(WPEEvent) move = wpe_event_pointer_move_new(WPE_EVENT_POINTER_MOVE, view,
                                                              WPE_INPUT_SOURCE_MOUSE, now, 0, x, y, 0, 0);
        g_autoptr(WPEEvent) down =
            wpe_event_pointer_button_new(WPE_EVENT_POINTER_DOWN, view, WPE_INPUT_SOURCE_MOUSE, now,
                                         WPE_MODIFIER_POINTER_BUTTON1, 1, x, y, 1);
        g_autoptr(WPEEvent) up = wpe_event_pointer_button_new(WPE_EVENT_POINTER_UP, view,
                                                              WPE_INPUT_SOURCE_MOUSE, now, 0, 1, x, y, 0);
        wpe_view_event(view, move);
        wpe_view_event(view, down);
        wpe_view_event(view, up);
    } else if (sscanf(line, "section %d", &section) == 1 && section >= 0 && section <= 2) {
        const char *scripts[] = {"scrollTo(0,0)", "document.querySelector('#light').scrollIntoView()",
                                 "document.querySelector('#night').scrollIntoView()"};
        webkit_web_view_evaluate_javascript(web, scripts[section], -1, NULL, NULL, NULL, NULL, NULL);
    }
    return G_SOURCE_CONTINUE;
}

static void title(WebKitWebView *page, GParamSpec *spec, gpointer data) {
    g_printerr("fixture %s\n", webkit_web_view_get_title(page));
}

static void terminated(WebKitWebView *page, WebKitWebProcessTerminationReason reason, gpointer data) {
    g_error("Web process terminated (%d)", reason);
}

int main(int argc, char **argv) {
    g_autoptr(GError) error = NULL;
    g_autofree char *html = NULL;
    if (argc != 2 || !g_file_get_contents(argv[1], &html, NULL, &error))
        g_error("Expected a readable local fixture");
    WPEDisplay *d = wpe_display_headless_new();
    if (!wpe_display_connect(d, &error))
        g_error("WPE display: %s", error->message);
    wpe_display_set_primary(d);
    wpe_display_set_available_input_devices(d, WPE_AVAILABLE_INPUT_DEVICE_MOUSE);
    WebKitNetworkSession *session = webkit_network_session_new_ephemeral();
    web = g_object_new(WEBKIT_TYPE_WEB_VIEW, "display", d, "network-session", session, NULL);
    webkit_settings_set_media_playback_requires_user_gesture(webkit_web_view_get_settings(web), FALSE);
    view = webkit_web_view_get_wpe_view(web);
    top = wpe_display_create_toplevel(d, 1);
    wpe_toplevel_resized(top, 900, 600);
    wpe_view_set_toplevel(view, top);
    g_signal_connect(view, "buffer-rendered", G_CALLBACK(frame), NULL);
    g_signal_connect(web, "notify::title", G_CALLBACK(title), NULL);
    g_signal_connect(web, "web-process-terminated", G_CALLBACK(terminated), NULL);
    loop = g_main_loop_new(NULL, FALSE);
    GIOChannel *in = g_io_channel_unix_new(0);
    g_io_add_watch(in, G_IO_IN | G_IO_HUP | G_IO_ERR, input, NULL);
    webkit_web_view_load_html(web, html, NULL);
    g_main_loop_run(loop);
    g_io_channel_unref(in);
    wpe_view_set_toplevel(view, NULL);
    g_object_unref(top);
    g_object_unref(web);
    g_object_unref(session);
    g_object_unref(d);
    g_main_loop_unref(loop);
    if (context)
        eglDestroyContext(display, context);
    g_free(pixels);
    return 0;
}
