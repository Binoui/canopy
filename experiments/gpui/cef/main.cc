// One off-screen CEF page. Chromium owns the message loop and renderer processes.
#include "include/base/cef_bind.h"
#include "include/base/cef_callback.h"
#include "include/cef_app.h"
#include "include/cef_client.h"
#include "include/cef_cookie.h"
#include "include/cef_parser.h"
#include "include/wrapper/cef_closure_task.h"

#include "blocking.h"
#include "logins.h"
#include "navigation.h"
#include "texture.h"

#include <bit>
#include <cerrno>
#include <charconv>
#include <chrono>
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <iostream>
#include <poll.h>
#include <string>
#include <string_view>
#include <thread>

namespace {
enum class Mode { Fixture, Sites, Browser };
// GPUI supplies named keys or a Unicode scalar. Chromium expects a virtual key
// for keydown/up, and separate UTF-16 character events for text input.
void SendKey(CefBrowserHost &host, std::string_view token) {
    CefKeyEvent event;
    uint32_t text = 0;
    if (token == "enter")
        event.windows_key_code = text = 13;
    else if (token == "backspace")
        event.windows_key_code = 8;
    else if (token == "tab")
        event.windows_key_code = 9;
    else if (token == "escape")
        event.windows_key_code = 27;
    else if (token == "left")
        event.windows_key_code = 37;
    else if (token == "up")
        event.windows_key_code = 38;
    else if (token == "right")
        event.windows_key_code = 39;
    else if (token == "down")
        event.windows_key_code = 40;
    else {
        const auto end = token.data() + token.size();
        auto [ptr, ec] = std::from_chars(token.data(), end, text);
        if (ec != std::errc{} || ptr != end || text < 32 || text > 0x10ffff ||
            (text >= 0xd800 && text <= 0xdfff))
            return;
        if (text >= 'a' && text <= 'z')
            event.windows_key_code = text - 'a' + 'A';
        else if ((text >= 'A' && text <= 'Z') || (text >= '0' && text <= '9') || text == ' ')
            event.windows_key_code = text;
        if (text >= 'A' && text <= 'Z')
            event.modifiers = EVENTFLAG_SHIFT_DOWN;
    }
    event.type = KEYEVENT_RAWKEYDOWN;
    host.SendKeyEvent(event);
    auto character = [&](char16_t ch) {
        CefKeyEvent input = event;
        input.type = KEYEVENT_CHAR;
        input.windows_key_code = input.character = input.unmodified_character = ch;
        host.SendKeyEvent(input);
    };
    if (text > 0xffff) {
        text -= 0x10000;
        character(0xd800 + (text >> 10));
        character(0xdc00 + (text & 1023));
    } else if (text) {
        character(text);
    }
    event.type = KEYEVENT_KEYUP;
    host.SendKeyEvent(event);
}

class Page final : public CefClient,
                   public CefRenderHandler,
                   public CefDisplayHandler,
                   public CefNavigationEntryVisitor,
                   public CefLoadHandler,
                   public CefPermissionHandler,
                   public CefLifeSpanHandler,
                   public CefRequestHandler {
  public:
    Page(Mode mode, CefRefPtr<Blocker> blocker) : mode_(mode), blocker_(blocker) {}
    CefRefPtr<CefRenderHandler> GetRenderHandler() override { return this; }
    CefRefPtr<CefDisplayHandler> GetDisplayHandler() override { return this; }
    CefRefPtr<CefLoadHandler> GetLoadHandler() override { return this; }
    CefRefPtr<CefPermissionHandler> GetPermissionHandler() override { return this; }
    CefRefPtr<CefLifeSpanHandler> GetLifeSpanHandler() override { return this; }
    CefRefPtr<CefRequestHandler> GetRequestHandler() override { return this; }
    void GetViewRect(CefRefPtr<CefBrowser>, CefRect &rect) override { rect = CefRect(0, 0, width_, height_); }

    void OnPaint(CefRefPtr<CefBrowser>, PaintElementType type, const RectList &, const void *bgra, int width,
                 int height) override {
        if (type != PET_VIEW || closing_)
            return;
        // OnPaint already owns a CPU image. Any Chromium readback preceded this callback.
        using namespace std::chrono;
        const uint64_t stamp = duration_cast<microseconds>(system_clock::now().time_since_epoch()).count();
        static_assert(std::endian::native == std::endian::little);
        const uint32_t header[] = {uint32_t(width), uint32_t(height), mode_ == Mode::Sites ? 5u : 2u, 0};
        const uint16_t length = origin_.size();
        if (fwrite(header, sizeof header, 1, stdout) != 1 || fwrite(&stamp, sizeof stamp, 1, stdout) != 1 ||
            (mode_ == Mode::Sites && (fwrite(&length, sizeof length, 1, stdout) != 1 ||
                                      fwrite(origin_.data(), 1, length, stdout) != length)) ||
            fwrite(bgra, size_t(width) * height * 4, 1, stdout) != 1 || fflush(stdout)) {
            Close();
        }
    }

    void OnAcceleratedPaint(CefRefPtr<CefBrowser>, PaintElementType type, const RectList &,
                            const CefAcceleratedPaintInfo &info) override {
        if (type == PET_VIEW)
            textures.Inspect(info);
    }

    TextureCheck textures;
    bool failed = false;

    void OnAddressChange(CefRefPtr<CefBrowser> browser, CefRefPtr<CefFrame> frame,
                         const CefString &url) override {
        if (mode_ == Mode::Browser && frame->IsMain())
            browser->GetHost()->GetNavigationEntries(this, true);
        if (mode_ != Mode::Sites || !frame->IsMain())
            return;
        CefURLParts parts;
        origin_.clear();
        if (CefParseURL(url, parts)) {
            origin_ = CefString(&parts.origin).ToString();
            if (origin_.ends_with('/'))
                origin_.pop_back();
            if (origin_.size() > UINT16_MAX)
                origin_.clear();
        }
    }

    bool Visit(CefRefPtr<CefNavigationEntry> entry, bool current, int index, int) override {
        if (current && browser_) {
            const int previous = navigation_.document();
            navigation_.address(browser_, entry->GetURL().ToString(), index);
            if (navigation_.document() != previous)
                logins_->inspect(browser_, navigation_.document());
        }
        return false;
    }

    void OnLoadStart(CefRefPtr<CefBrowser> browser, CefRefPtr<CefFrame> frame, TransitionType) override {
        if (mode_ == Mode::Browser && frame->IsMain()) {
            if (blocker_)
                CefPostTask(TID_IO, base::BindOnce(&Blocker::clear_loading_origin, blocker_));
            navigation_.commit(browser, frame->GetURL().ToString());
            logins_->reset();
        }
    }

    void OnLoadingStateChange(CefRefPtr<CefBrowser>, bool loading, bool, bool) override {
        if (blocker_ && !loading)
            CefPostTask(TID_IO, base::BindOnce(&Blocker::clear_loading_origin, blocker_));
    }

    CefRefPtr<CefResourceRequestHandler> GetResourceRequestHandler(
        CefRefPtr<CefBrowser> browser, CefRefPtr<CefFrame> frame, CefRefPtr<CefRequest> request, bool, bool download,
        const CefString &initiator, bool &) override {
        return blocker_ && !download ? blocker_->handler(browser, frame, request, initiator) : nullptr;
    }

    void OnDocumentAvailableInMainFrame(CefRefPtr<CefBrowser> browser) override {
        if (mode_ == Mode::Browser)
            logins_->inspect(browser, navigation_.document());
    }

    void OnLoadError(CefRefPtr<CefBrowser>, CefRefPtr<CefFrame> frame, ErrorCode code, const CefString &,
                     const CefString &failed_url) override {
        if (mode_ == Mode::Browser && frame->IsMain()) {
            if (code != ERR_ABORTED)
                logins_->reset();
            navigation_.failed(code, failed_url.ToString());
        }
    }

    void OnLoadEnd(CefRefPtr<CefBrowser>, CefRefPtr<CefFrame> frame, int status) override {
        if (mode_ == Mode::Browser && frame->IsMain()) {
            if (auto cookies = CefCookieManager::GetGlobalManager(nullptr))
                cookies->FlushStore(nullptr);
        }
        if (mode_ == Mode::Sites && frame->IsMain() && !origin_.empty())
            fprintf(stderr, "CEF Complete %s (%d)\n", origin_.c_str(), status);
    }

    bool OnBeforeBrowse(CefRefPtr<CefBrowser>, CefRefPtr<CefFrame> frame, CefRefPtr<CefRequest> request, bool,
                        bool redirect) override {
        if (mode_ == Mode::Fixture || !frame->IsMain())
            return false;
        const auto url = request->GetURL().ToString();
        if (mode_ == Mode::Browser)
            return !navigation_.allow(url, redirect);
        return !url.starts_with("https://") && url != "about:blank" && !url.starts_with("blob:https://");
    }

    // The preview owns a single page and offers no permission dialogs.
    bool OnBeforePopup(CefRefPtr<CefBrowser>, CefRefPtr<CefFrame>, int, const CefString &, const CefString &,
                       WindowOpenDisposition, bool, const CefPopupFeatures &, CefWindowInfo &,
                       CefRefPtr<CefClient> &, CefBrowserSettings &, CefRefPtr<CefDictionaryValue> &,
                       bool *) override {
        return true;
    }

    bool OnShowPermissionPrompt(CefRefPtr<CefBrowser>, uint64_t, const CefString &, uint32_t,
                                CefRefPtr<CefPermissionPromptCallback> callback) override {
        callback->Continue(CEF_PERMISSION_RESULT_DENY);
        return true;
    }

    bool OnRequestMediaAccessPermission(CefRefPtr<CefBrowser>, CefRefPtr<CefFrame>, const CefString &,
                                        uint32_t, CefRefPtr<CefMediaAccessCallback> callback) override {
        callback->Cancel();
        return true;
    }

    void OnTitleChange(CefRefPtr<CefBrowser>, const CefString &title) override {
        if (mode_ == Mode::Browser)
            navigation_.title(title);
        else if (mode_ == Mode::Fixture)
            fprintf(stderr, "fixture %s\n", title.ToString().c_str());
    }

    bool OnConsoleMessage(CefRefPtr<CefBrowser>, cef_log_severity_t, const CefString &message,
                          const CefString &, int) override {
        if (mode_ == Mode::Fixture)
            fprintf(stderr, "CEF page %s\n", message.ToString().c_str());
        return true;
    }

    void OnAfterCreated(CefRefPtr<CefBrowser> browser) override {
        browser_ = browser;
        if (mode_ == Mode::Browser) {
            logins_ = new Logins;
            observer_ = browser->GetHost()->AddDevToolsMessageObserver(logins_);
            logins_->attach(browser);
        }
        browser->GetHost()->SetFocus(true);
    }

    void OnBeforeClose(CefRefPtr<CefBrowser>) override {
        observer_ = nullptr;
        browser_ = nullptr;
        CefQuitMessageLoop();
    }

    void OnRenderProcessTerminated(CefRefPtr<CefBrowser>, TerminationStatus, int code,
                                   const CefString &reason) override {
        failed = true;
        fprintf(stderr, "CEF renderer terminated (%d) %s\n", code, reason.ToString().c_str());
        Close();
    }

    void Close() {
        if (!closing_ && browser_) {
            closing_ = true;
            browser_->GetHost()->CloseBrowser(true);
        }
    }

    void Input(const std::string &line) {
        if (closing_ || !browser_)
            return;
        auto host = browser_->GetHost();
        int w, h, section;
        const auto action = std::string_view(line).substr(0, line.find(' '));
        if (sscanf(line.c_str(), "resize %d %d", &w, &h) == 2 && w > 0 && h > 0 && w <= 3840 && h <= 2160) {
            width_ = w;
            height_ = h;
            host->WasResized();
        } else if (mode_ == Mode::Browser && (line == "theme dark" || line == "theme light")) {
            auto scheme = CefDictionaryValue::Create();
            scheme->SetString("name", "prefers-color-scheme");
            scheme->SetString("value", line.substr(6));
            auto features = CefListValue::Create();
            features->SetDictionary(0, scheme);
            auto params = CefDictionaryValue::Create();
            params->SetList("features", features);
            host->ExecuteDevToolsMethod(0, "Emulation.setEmulatedMedia", params);
        } else if (mode_ == Mode::Browser && line.starts_with("load ")) {
            navigation_.load(browser_, std::string_view(line).substr(5));
        } else if (mode_ == Mode::Browser && (line == "logins on" || line == "logins off")) {
            logins_->enable(browser_, navigation_.document(), line == "logins on");
        } else if (mode_ == Mode::Browser && line.starts_with("fill ")) {
            logins_->fill(browser_, navigation_.document(), std::string_view(line).substr(5));
        } else if (mode_ == Mode::Browser && line == "blank") {
            logins_->reset();
            navigation_.blank(browser_);
        } else if (mode_ == Mode::Browser && line == "stop") {
            navigation_.stop(browser_);
            logins_->inspect(browser_, navigation_.document());
        } else if (mode_ == Mode::Sites && line.starts_with("site https://")) {
            browser_->GetMainFrame()->LoadURL(line.substr(5));
        } else if (mode_ == Mode::Sites && line == "back" && browser_->CanGoBack()) {
            browser_->GoBack();
        } else if (mode_ == Mode::Sites && line == "forward" && browser_->CanGoForward()) {
            browser_->GoForward();
        } else if (mode_ == Mode::Sites && line == "reload") {
            browser_->Reload();
        } else if (mode_ != Mode::Fixture && line.starts_with("key ")) {
            SendKey(*host, std::string_view(line).substr(4));
        } else if (action == "click" || action == "scroll" ||
                   (mode_ != Mode::Fixture && (action == "down" || action == "up" || action == "move"))) {
            double x, y, delta;
            const int count = sscanf(line.c_str(), "%*s %lf %lf %lf", &x, &y, &delta);
            if (count != (action == "scroll" ? 3 : 2))
                return;
            CefMouseEvent mouse;
            mouse.x = std::lround(x);
            mouse.y = std::lround(y);
            mouse.modifiers = pressed_ ? EVENTFLAG_LEFT_MOUSE_BUTTON : 0;
            if (action == "scroll") {
                host->SendMouseWheelEvent(mouse, 0, std::lround(delta));
                return;
            }
            host->SendMouseMoveEvent(mouse, false);
            if (action == "click" || action == "down") {
                pressed_ = true;
                mouse.modifiers = EVENTFLAG_LEFT_MOUSE_BUTTON;
                host->SendMouseClickEvent(mouse, MBT_LEFT, false, 1);
            }
            if (action == "click" || action == "up") {
                pressed_ = false;
                mouse.modifiers = 0;
                host->SendMouseClickEvent(mouse, MBT_LEFT, true, 1);
            }
        } else if (mode_ == Mode::Fixture && sscanf(line.c_str(), "section %d", &section) == 1 &&
                   section >= 0 && section <= 2) {
            const char *scripts[] = {"scrollTo(0,0)", "document.querySelector('#light').scrollIntoView()",
                                     "document.querySelector('#night').scrollIntoView()"};
            browser_->GetMainFrame()->ExecuteJavaScript(scripts[section], {}, 0);
        }
    }

  private:
    CefRefPtr<CefBrowser> browser_;
    const Mode mode_;
    const CefRefPtr<Blocker> blocker_;
    Navigation navigation_;
    CefRefPtr<Logins> logins_;
    CefRefPtr<CefRegistration> observer_;
    std::string origin_;
    bool pressed_ = false;
    int width_ = 900, height_ = 600;
    bool closing_ = false;
    IMPLEMENT_REFCOUNTING(Page);
};

int RunBrowser(const CefMainArgs &args, std::string_view mode) {
    const bool check_textures = mode == "--check-textures";
    constexpr std::string_view prefix = "--sites=";
    const auto kind = mode == "--canopy"         ? Mode::Browser
                      : mode.starts_with(prefix) ? Mode::Sites
                                                 : Mode::Fixture;
    const std::string start = kind == Mode::Sites     ? std::string(mode.substr(prefix.size()))
                              : kind == Mode::Browser ? "about:blank"
                                                      : "file:///tmp/fixture.html";
    CefSettings settings;
    settings.windowless_rendering_enabled = true;
    CefString(&settings.root_cache_path) = "/tmp/probe/profile";
    if (kind == Mode::Browser) {
        CefString(&settings.cache_path) = "/tmp/probe/profile";
        settings.persist_session_cookies = true;
    }
    settings.log_severity = LOGSEVERITY_WARNING;
    const bool filtering = kind == Mode::Browser && Blocker::inherit();
    if (!CefInitialize(args, settings, nullptr, nullptr))
        return CefGetExitCode();
    CefWindowInfo window;
    window.SetAsWindowless(0);
    window.shared_texture_enabled = check_textures;
    CefBrowserSettings options;
    options.windowless_frame_rate = 60;
    auto blocker = filtering ? Blocker::start() : nullptr;
    CefRefPtr<Page> page = new Page(kind, blocker);
    int result = 0;
    if (!CefBrowserHost::CreateBrowserSync(window, page, start, options, nullptr, nullptr)) {
        fprintf(stderr, "Failed to create CEF page\n");
        result = 1;
    } else if (check_textures) {
        CefPostDelayedTask(TID_UI, base::BindOnce(&Page::Close, page), 4000);
        CefRunMessageLoop();
        fprintf(stderr, "CEF EGL imports %d/%d\n", page->textures.imported, page->textures.received);
        result = page->textures.imported && page->textures.imported == page->textures.received ? 0 : 1;
    } else {
        // Don't block CEF's UI thread waiting for input. A renderer failure can
        // also stop the message loop while the host still has the pipe open.
        std::jthread reader([page](std::stop_token stop) {
            setvbuf(stdin, nullptr, _IONBF, 0);
            pollfd input{fileno(stdin), POLLIN, 0};
            std::string line;
            while (!stop.stop_requested()) {
                int ready = poll(&input, 1, 100);
                if (ready == 0 || (ready < 0 && errno == EINTR))
                    continue;
                if (ready < 0 || !std::getline(std::cin, line)) {
                    CefPostTask(TID_UI, base::BindOnce(&Page::Close, page));
                    return;
                }
                CefPostTask(TID_UI, base::BindOnce(&Page::Input, page, line));
            }
        });
        CefRunMessageLoop();
    }
    if (page->failed)
        result = 1;
    if (blocker)
        blocker->stop();
    page = nullptr;
    blocker = nullptr;
    CefShutdown();
    fprintf(stderr, "CEF shutdown complete\n");
    return result;
}
} // namespace

int main(int argc, char **argv) {
    CefMainArgs args(argc, argv);
    const int subprocess = CefExecuteProcess(args, nullptr, nullptr);
    // Chromium can reset the Linux stack guard after forking. Finish a child
    // here, without returning through the pre-fork main frame.
    if (subprocess >= 0)
        std::exit(subprocess);
    return RunBrowser(args, argc > 1 ? argv[1] : "");
}
