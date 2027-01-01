// Chromium owns the message loop and renderer processes for off-screen pages.
#include "include/base/cef_bind.h"
#include "include/base/cef_callback.h"
#include "include/cef_app.h"
#include "include/cef_client.h"
#include "include/cef_cookie.h"
#include "include/cef_parser.h"
#include "include/cef_string_visitor.h"
#include "include/wrapper/cef_closure_task.h"

#include "audio.h"
#include "blocking.h"
#include "browsing_data.h"
#include "dialogs.h"
#include "downloads.h"
#include "drag.h"
#include "favicon.h"
#include "gpu.h"
#include "gtk_cookies.h"
#include "gtk_storage.h"
#include "http_auth.h"
#include "import_cookies.h"
#include "keyboard.h"
#include "logins.h"
#include "page_text.h"
#include "navigation.h"
#include "permissions.h"
#include "printing.h"
#include "uploads.h"
#include "worker.h"

#include <atomic>
#include <bit>
#include <cerrno>
#include <charconv>
#include <chrono>
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <iostream>
#include <map>
#include <poll.h>
#include <string>
#include <string_view>
#include <thread>

namespace {
enum class Mode { Fixture, Sites, Browser, Popup };

constexpr int max_frame_width = 7680, max_frame_height = 4320;
constexpr size_t max_frame_bytes = size_t(max_frame_width) * max_frame_height * 4;

bool ValidFrame(int width, int height) {
    return width > 0 && width <= max_frame_width && height > 0 && height <= max_frame_height &&
           size_t(width) * height <= max_frame_bytes / 4;
}

struct Viewport {
    int width = 900, height = 600, fps = 60;
    float scale = 1;

    float DeviceScale() const {
        return std::min({scale, float(max_frame_width) / width, float(max_frame_height) / height});
    }
};

bool ReferenceInput(std::string_view action) {
    return action == "down" || action == "up" || action == "edit" ||
           action == "right" || action == "middle";
}

// Search results put the title in a heading, followed by the site's address.
constexpr char link_text_script[] = R"js((url => {
    const links = [...document.querySelectorAll('a:hover'), ...document.links];
    const link = links.find(a => a.href === url) ?? document.querySelector('a:hover');
    const lines = [link?.querySelector('h1,h2,h3,h4')?.innerText, link?.innerText,
                   link?.getAttribute('aria-label'), link?.querySelector('img[alt]')?.alt, link?.title];
    return lines.flatMap(text => (text ?? '').split('\n')).map(text => text.trim()).find(Boolean)?.slice(0, 200) ?? '';
}))js";

std::string RestoreScroll(int y) {
    return R"js((target => {
        const cancel = new AbortController();
        const options = {capture: true, passive: true, signal: cancel.signal};
        for (const type of ['wheel', 'keydown', 'pointerdown', 'touchstart'])
            addEventListener(type, () => cancel.abort(), options);
        const url = location.href;
        const retries = [100, 300, 600, 1000];
        let last = scrollY;
        function restore() {
            if (cancel.signal.aborted || location.href !== url || Math.abs(scrollY - last) > 1)
                return cancel.abort();
            scrollTo({top: target, behavior: 'instant'});
            last = scrollY;
            if (Math.abs(last - target) <= 1 || retries.length === 0)
                return cancel.abort();
            setTimeout(restore, retries.shift());
        }
        restore();
    }))js" "(" + std::to_string(y) + ")";
}

class Page;
class DevTools;

struct Inspection {
    int request, target;
    CefPoint point;
    bool Matches(const Inspection &other) const { return request == other.request && target == other.target; }
};

class Session final : public CefBaseRefCounted {
  public:
    explicit Session(bool private_session) : private_session(private_session) {}
    const bool private_session;
    std::unique_ptr<GpuFrames> gpu;
    CefRefPtr<Page> active, companion, reference;
    std::map<int, CefRefPtr<Page>> provisional;
    std::map<int, CefRefPtr<Page>> parked;
    std::map<int, CefRefPtr<Page>> transfers;
    Downloads::Controls downloads;
    CefRefPtr<BrowsingData> clearing;
    HttpAuth auth;
    int live = 0;
    bool failed = false;

    bool native = false;
    Page *Focused() const { return reference_focused_ ? reference.get() : native ? nullptr : active.get(); }
    void Detach(Page *page);
    void ReplaceActive();
    void Input(std::string line);
    void Close();

  private:
    void Dispatch(const std::string &line);
    void Inspect(Inspection inspection);
    void CheckInspector();
    void CloseInspector(int document);
    bool Inspecting() const;
    CefRefPtr<DevTools> inspector_;
    std::optional<Inspection> reopen_;
    friend class DevTools;
    CefRefPtr<Page> NewPage();
    CefRefPtr<Page> Take(int document);
    void SetRole(CefRefPtr<Page> &role, CefRefPtr<Page> page);
    void Refocus(bool focus_reference);
    void Companion(int document);
    void Reference(int document);
    void Select(CefRefPtr<Page> next, int peer);
    void ViewInput(std::string_view command, std::string_view args);

    friend class Page;
    bool reference_focused_ = false;
    std::string theme_;
    IMPLEMENT_REFCOUNTING(Session);
};

class Page final : public CefClient,
                   public CefDialogHandler,
                   public CefDragHandler,
                   public CefJSDialogHandler,
                   public CefDownloadHandler,
                   public CefFocusHandler,
                   public CefRenderHandler,
                   public CefDisplayHandler,
                   public CefFindHandler,
                   public CefContextMenuHandler,
                   public CefNavigationEntryVisitor,
                   public CefDevToolsMessageObserver,
                   public CefLoadHandler,
                   public CefLifeSpanHandler,
                   public CefRequestHandler {
  public:
    Page(Session &session, Mode mode, CefRefPtr<Blocker> blocker, CefRefPtr<Audio> audio)
        : session_(session), mode_(mode), blocker_(blocker), audio_(audio) {}
    bool Create(const std::string &url, bool check_textures = false) {
        CefWindowInfo window;
        window.SetAsWindowless(0);
        window.shared_texture_enabled = check_textures || session_.gpu;
        CefBrowserSettings options;
        options.windowless_frame_rate = viewport_.fps;
        auto extra = CefDictionaryValue::Create();
        extra->SetBool("permissions", mode_ == Mode::Browser);
        return CefBrowserHost::CreateBrowserSync(window, this, url, options, extra, nullptr) != nullptr;
    }

    CefRefPtr<CefAudioHandler> GetAudioHandler() override { return audio_; }
    CefRefPtr<CefRenderHandler> GetRenderHandler() override { return this; }
    CefRefPtr<CefDisplayHandler> GetDisplayHandler() override { return this; }
    CefRefPtr<CefFocusHandler> GetFocusHandler() override { return this; }

    void OnImeCompositionRangeChanged(CefRefPtr<CefBrowser>, const CefRange &, const RectList &bounds) override {
        const int doc = popup_document_ ? popup_document_ : navigation_.document();
        if (!doc || !AcceptsInput() || bounds.empty() || bounds.size() > 4096)
            return;
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "composition");
        event->SetInt("document", doc);
        auto boxes = CefListValue::Create();
        for (const auto &rect : bounds) {
            auto box = CefListValue::Create();
            box->SetInt(0, rect.x);
            box->SetInt(1, rect.y);
            box->SetInt(2, rect.width);
            box->SetInt(3, rect.height);
            boxes->SetList(boxes->GetSize(), box);
        }
        event->SetList("bounds", boxes);
        SendEvent(event);
    }

    void OnTextSelectionChanged(CefRefPtr<CefBrowser> browser, const CefString &text, const CefRange &) override {
        keyboard_.Selection(browser->GetFocusedFrame(), text);
    }

    bool OnSetFocus(CefRefPtr<CefBrowser>, FocusSource) override {
        return !AcceptsInput();
    }

    CefRefPtr<CefJSDialogHandler> GetJSDialogHandler() override { return this; }

    bool OnJSDialog(CefRefPtr<CefBrowser>, const CefString &origin, JSDialogType type, const CefString &message,
                    const CefString &initial, CefRefPtr<CefJSDialogCallback> callback, bool &suppress) override {
        const int doc = popup_document_ ? popup_document_ : navigation_.document();
        if (!doc || closing_ || unseen_ || dialogs_.pending() || printing_->choosing()) {
            suppress = true;
            return false;
        }
        CancelPointer();
        LeaveFullscreen();
        const char *kind = type == JSDIALOGTYPE_ALERT ? "alert" : type == JSDIALOGTYPE_CONFIRM ? "confirm" : "prompt";
        dialogs_.open(doc, callback, kind, origin, message, initial);
        return true;
    }

    bool OnBeforeUnloadDialog(CefRefPtr<CefBrowser>, const CefString &, bool reload,
                              CefRefPtr<CefJSDialogCallback> callback) override {
        const int doc = popup_document_ ? popup_document_ : navigation_.document();
        if (!doc || closing_ || unseen_) {
            callback->Continue(true, {});
            return true;
        }
        CancelPointer();
        LeaveFullscreen();
        dialogs_.cancel();
        const char *action = navigation_.closing()                 ? "close"
                             : reload || navigation_.reloading() ? "reload"
                                                                 : "leave";
        dialogs_.open(doc, callback, "leave", {}, {}, {}, action, navigation_.pending_request());
        return true;
    }

    void OnResetDialogState(CefRefPtr<CefBrowser>) override { dialogs_.cancel(); }

    CefRefPtr<CefDialogHandler> GetDialogHandler() override { return this; }

    bool OnFileDialog(CefRefPtr<CefBrowser>, FileDialogMode mode, const CefString &, const CefString &,
                      const std::vector<CefString> &, const std::vector<CefString> &, const std::vector<CefString> &,
                      CefRefPtr<CefFileDialogCallback> callback) override {
        CancelPointer();
        files_.open(mode_ == Mode::Browser && AcceptsInput() ? navigation_.document() : 0, mode, callback);
        return true;
    }

    CefRefPtr<CefPrintHandler> GetPrintHandler() override { return printing_->handler(); }

    int InteractiveDocument() const {
        return AcceptsInput() ? VisibleDocument() : 0;
    }

    int VisibleDocument() const {
        if (unseen_ || closing_ || dialogs_.pending() || widget_id_)
            return 0;
        if (mode_ == Mode::Popup)
            return opener_->navigation_.document() == opener_document_ ? popup_document_ : 0;
        if (mode_ != Mode::Browser || !Visible() || navigation_.closing() || navigation_.loading() ||
            navigation_.traversing() || !navigation_.can_read(navigation_.document()))
            return 0;
        return navigation_.document();
    }

    CefRefPtr<CefDownloadHandler> GetDownloadHandler() override { return downloads_ ? this : nullptr; }

    bool CanDownload(CefRefPtr<CefBrowser> browser, const CefString &, const CefString &) override {
        if (!downloads_->active)
            return false;
        // For an open that returns an attachment, Chromium aborts the navigation
        // before OnBeforeDownload. Keep the blank browser until the transfer ends.
        if (mode_ == Mode::Browser && session_.active != this)
            session_.transfers.emplace(browser->GetIdentifier(), this);
        return true;
    }

    bool OnBeforeDownload(CefRefPtr<CefBrowser> browser, CefRefPtr<CefDownloadItem> item, const CefString &name,
                          CefRefPtr<CefBeforeDownloadCallback> callback) override {
        return downloads_->OnBeforeDownload(browser, item, name, callback);
    }

    void OnDownloadUpdated(CefRefPtr<CefBrowser> browser, CefRefPtr<CefDownloadItem> item,
                           CefRefPtr<CefDownloadItemCallback> callback) override {
        downloads_->OnDownloadUpdated(browser, item, callback);
        if (downloads_->active && item->IsValid() && !item->IsInProgress() && !downloads_->pending() && browser &&
            session_.transfers.contains(browser->GetIdentifier()))
            Close();
    }

    CefRefPtr<CefLoadHandler> GetLoadHandler() override { return this; }
    CefRefPtr<CefPermissionHandler> GetPermissionHandler() override { return permissions_; }
    CefRefPtr<CefLifeSpanHandler> GetLifeSpanHandler() override { return this; }
    CefRefPtr<CefRequestHandler> GetRequestHandler() override { return this; }

    bool GetAuthCredentials(CefRefPtr<CefBrowser> browser, const CefString &, bool proxy, const CefString &host,
                            int port, const CefString &, const CefString &, CefRefPtr<CefAuthCallback> callback) override {
        if ((mode_ != Mode::Browser && mode_ != Mode::Popup) || !browser || host.empty() || port < 1 || port > 65535)
            return false;
        return CefPostTask(TID_UI, base::BindOnce(&Page::Challenge, CefRefPtr<Page>(this), browser,
                                                 auth_revision_.load(), proxy, host.ToString(), port, callback));
    }

    void GetViewRect(CefRefPtr<CefBrowser>, CefRect &rect) override {
        rect = CefRect(0, 0, viewport_.width, viewport_.height);
    }

    bool GetScreenInfo(CefRefPtr<CefBrowser>, CefScreenInfo &screen) override {
        screen.device_scale_factor = viewport_.DeviceScale();
        screen.rect = screen.available_rect = CefRect(0, 0, viewport_.width, viewport_.height);
        return true;
    }

    void OnPopupShow(CefRefPtr<CefBrowser>, bool show) override {
        EndWidget();
        const int document = popup_document_ ? popup_document_ : navigation_.document();
        if (show && document && !closing_) {
            if (drag_)
                EndDrag();
            static int next_id = 0;
            widget_document_ = document;
            widget_id_ = ++next_id;
        }
    }

    void OnPopupSize(CefRefPtr<CefBrowser>, const CefRect &rect) override {
        widget_rect_ = rect;
    }

    void OnPaint(CefRefPtr<CefBrowser>, PaintElementType type, const RectList &, const void *bgra, int width,
                 int height) override {
        if (!CanPaint(type) || !ValidFrame(width, height))
            return;
        if (!PaintHeader(type, width, height, false) ||
            fwrite(bgra, size_t(width) * height * 4, 1, stdout) != 1 || fflush(stdout)) {
            Close();
        }
    }

    void OnAcceleratedPaint(CefRefPtr<CefBrowser>, PaintElementType type, const RectList &,
                            const CefAcceleratedPaintInfo &info) override {
        if (!CanPaint(type))
            return;
        if (!session_.gpu)
            return textures.Inspect(info);
        const auto size = info.extra.coded_size;
        auto rect = info.extra.content_rect;
        if (!rect.width || !rect.height)
            rect = info.extra.visible_rect;
        if (!ValidFrame(rect.width, rect.height) || size.width <= 0 || size.height <= 0 ||
            rect.x < 0 || rect.y < 0 || rect.x > size.width - rect.width || rect.y > size.height - rect.height)
            return;
        if (!PaintHeader(type, rect.width, rect.height, true) || fflush(stdout) || !session_.gpu->Paint(info, rect)) {
            fprintf(stderr, "CEF GPU frame transfer failed\n");
            session_.failed = true;
            session_.Close();
        }
    }

    TextureCheck textures;

    CefRefPtr<CefDragHandler> GetDragHandler() override { return this; }

    bool OnDragEnter(CefRefPtr<CefBrowser>, CefRefPtr<CefDragData>, DragOperationsMask) override {
        if (entry_ == DragEntry::Requested)
            return false;
        entry_ = DragEntry::ChangedWidget;
        return true;
    }

    bool StartDragging(CefRefPtr<CefBrowser>, CefRefPtr<CefDragData> data, DragOperationsMask allowed,
                       int, int) override {
        if (!press_ || drag_ || !CanDrag() || !(mouse_.modifiers & EVENTFLAG_LEFT_MOUSE_BUTTON))
            return false;
        auto payload = data->Clone();
        payload->ResetFileContents();
        payload->ClearFilenames();
        drag_.emplace(press_, navigation_.document(), DragOrigin::Page, payload);
        target_.allowed = allowed;
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "dragstart");
        event->SetInt("document", drag_->document);
        event->SetInt("id", drag_->id);
        if (data->IsLink() && !data->IsFile())
            event->SetString("url", data->GetLinkURL());
        SendEvent(event);
        if (inside_)
            DragMove(mouse_, false);
        return true;
    }

    void UpdateDragCursor(CefRefPtr<CefBrowser>, DragOperation op) override {
        if (!target_.pending()) {
            if (drag_)
                EndDrag();
            return;
        }
        auto result = target_.feedback(op);
        if (!drag_ || target_.pending())
            return;
        if (target_.deferred()) {
            const bool release = target_.released();
            target_.leave();
            return DragMove(drag_->position, release);
        }
        if (!result)
            return;
        if (*result == DRAG_OPERATION_NONE)
            return EndDrag(result);
        drag_->ready = result;
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "dragready");
        event->SetInt("document", drag_->document);
        event->SetInt("id", drag_->id);
        SendEvent(event);
    }

    CefRefPtr<CefContextMenuHandler> GetContextMenuHandler() override { return this; }

    void OnBeforeContextMenu(CefRefPtr<CefBrowser>, CefRefPtr<CefFrame>, CefRefPtr<CefContextMenuParams> params,
                             CefRefPtr<CefMenuModel> model) override {
        model->Clear();
        if (mode_ != Mode::Browser || session_.Focused() != this || !navigation_.document() || closing_)
            return;
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "menu");
        event->SetInt("document", navigation_.document());
        event->SetInt("x", params->GetXCoord());
        event->SetInt("y", params->GetYCoord());
        event->SetString("link", params->GetLinkUrl());
        event->SetString("image", params->HasImageContents() ? params->GetSourceUrl() : CefString());
        event->SetBool("selection", !params->GetSelectionText().empty());
        event->SetBool("editable", params->IsEditable());
        SendEvent(event);
    }

    CefRefPtr<CefFindHandler> GetFindHandler() override { return this; }

    void OnFindResult(CefRefPtr<CefBrowser> browser, int, int count, const CefRect &rect, int active,
                      bool final) override {
        if (!finding_ || !final || closing_ || session_.active != this)
            return;
        // Off-screen Chromium can select a match without scrolling it into view.
        if (active > 0 && rect.height && (rect.y < 0 || rect.y + rect.height > viewport_.height)) {
            const double scale = std::pow(1.2, browser->GetHost()->GetZoomLevel());
            const int delta = std::lround((rect.y - viewport_.height / 2.) / scale);
            browser->GetMainFrame()->ExecuteJavaScript(
                "window.scrollBy({top:" + std::to_string(delta) + ",behavior:'instant'})", {}, 0);
        }
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "matches");
        event->SetInt("document", navigation_.document());
        event->SetInt("count", std::max(count, 0));
        event->SetInt("active", std::max(active, 0));
        SendEvent(event);
    }

    void OnAddressChange(CefRefPtr<CefBrowser> browser, CefRefPtr<CefFrame> frame,
                         const CefString &url) override {
        if (mode_ == Mode::Browser && !closing_ && frame->IsMain()) {
            if (drag_)
                EndDrag();
            browser->GetHost()->GetNavigationEntries(this, true);
        }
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

    bool Visit(CefRefPtr<CefNavigationEntry> entry, bool current, int, int) override {
        if (current && browser_ && !closing_) {
            navigation_.address(browser_, entry);
            session_.auth.reconcile();
        }
        return false;
    }

    void OnDevToolsMethodResult(CefRefPtr<CefBrowser> browser, int id, bool ok, const void *data, size_t size) override {
        if (drag_ && drag_->delivery && id == drag_->delivery->response) {
            if (ok)
                return EndDrag(DRAG_OPERATION_COPY);
            return EndDrag();
        }
        passkeys_->inspect(browser, PasskeyDocument(), id, ok, data, size);
        if (page_text_.result(browser, navigation_, id, ok, data, size))
            return;
        if (id != picture_method_ && !links_.contains(id))
            return navigation_.result(browser, id, ok, data, size);
        auto value = ok ? CefParseJSON(data, size, JSON_PARSER_RFC) : nullptr;
        auto reply = value ? value->GetDictionary() : nullptr;
        if (id != picture_method_) {
            auto result = reply ? reply->GetDictionary("result") : nullptr;
            return SendLink(id, result ? result->GetString("value") : CefString());
        }
        picture_method_ = 0;
        if (!reply || !unseen_ || picture_document_ != navigation_.document())
            return;
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "picture");
        event->SetInt("document", picture_document_);
        event->SetString("jpeg", reply->GetString("data"));
        SendEvent(event);
    }

    void OnLoadStart(CefRefPtr<CefBrowser> browser, CefRefPtr<CefFrame> frame, TransitionType) override {
        if (frame->IsMain() && mode_ == Mode::Popup && !closing_) {
            InvalidateAuth();
            dialogs_.cancel();
            printing_->cancel();
            EndWidget();
            keyboard_ = {};
            const auto url = frame->GetURL();
            const auto initial = std::exchange(initial_url_, std::string{});
            const int previous = std::exchange(popup_document_, Navigation::next_document());
            logins_->reset();
            PopupEvent(url, !initial.empty() && initial == url.ToString() ? previous : 0);
        }
        if (mode_ == Mode::Browser && frame->IsMain() && !closing_) {
            if (popup_)
                popup_->Close();
            if (blocker_)
                CefPostTask(TID_IO, base::BindOnce(&Blocker::clear_loading_origin, blocker_, browser->GetIdentifier()));
            finding_ = false;
            const int previous = navigation_.document();
            if (!navigation_.loading())
                restore_y_ = 0;
            navigation_.start(frame->GetURL().ToString());
            if (navigation_.document() != previous)
                DocumentChanged(previous);
        }
    }

    void OnLoadingStateChange(CefRefPtr<CefBrowser> browser, bool loading, bool, bool) override {
        if (!loading)
            SchedulePicture(400, true);
        if (blocker_ && !loading)
            CefPostTask(TID_IO, base::BindOnce(&Blocker::clear_loading_origin, blocker_, browser->GetIdentifier()));
    }

    CefRefPtr<CefResourceRequestHandler> GetResourceRequestHandler(
        CefRefPtr<CefBrowser> browser, CefRefPtr<CefFrame> frame, CefRefPtr<CefRequest> request, bool, bool download,
        const CefString &initiator, bool &) override {
        return blocker_ && !download ? blocker_->handler(browser, frame, request, initiator) : nullptr;
    }

    void OnDocumentAvailableInMainFrame(CefRefPtr<CefBrowser> browser) override {
        // An autofocused popup can receive raw keys before its new renderer accepts IME input.
        if (mode_ == Mode::Popup && AcceptsInput())
            browser->GetHost()->SetFocus(true);
        if (logins_ && !closing_ && (session_.active == this || opener_ == session_.active))
            logins_->inspect(browser, popup_document_ ? popup_document_ : navigation_.document());
    }

    void OnLoadError(CefRefPtr<CefBrowser>, CefRefPtr<CefFrame> frame, ErrorCode code, const CefString &,
                     const CefString &failed_url) override {
        if (mode_ == Mode::Browser && frame->IsMain() && !closing_) {
            const auto url = failed_url.ToString();
            if (named_opener_ && navigation_.submitting() && !navigation_.submitting_to(url))
                return;
            if (code != ERR_ABORTED) {
                files_.cancel();
                permissions_->document(0);
                logins_->reset();
            }
            // Chromium reports ERR_ABORTED and an idle browser before starting a named replacement.
            if (code == ERR_ABORTED && named_opener_ && navigation_.pending_request() >= first_form_request) {
                navigation_.cancel_submission();
                auto finish = base::BindOnce(&Page::FinishAbortedTab, CefRefPtr<Page>(this), named_attempt_);
                CefPostDelayedTask(TID_UI, std::move(finish), 150);
                return;
            }
            const int request = navigation_.failed(code, url);
            session_.auth.reconcile();
            if (auto it = session_.provisional.find(request);
                it != session_.provisional.end() && it->second == this) {
                session_.provisional.erase(it);
                if (!session_.transfers.contains(browser_->GetIdentifier()))
                    CefPostTask(TID_UI, base::BindOnce(&Page::Close, CefRefPtr<Page>(this)));
            }
        }
    }

    void FinishAbortedTab(unsigned attempt) {
        if (attempt != named_attempt_ || closing_ || !browser_ || navigation_.pending_request() < first_form_request)
            return;
        if (!browser_->IsLoading()) {
            Navigation::reject(navigation_.pending_request(), ERR_ABORTED);
            Close();
        }
    }

    void OnScrollOffsetChanged(CefRefPtr<CefBrowser>, double, double y) override {
        if (drag_ && drag_->origin == DragOrigin::Files)
            EndDrag();
        if (!Visible() || !navigation_.document() || restore_y_ || closing_ || !std::isfinite(y))
            return;
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "scroll");
        event->SetInt("document", navigation_.document());
        event->SetInt("y", int(std::clamp(std::round(y), 0., 1e8)));
        SendEvent(event);
    }

    void OnLoadEnd(CefRefPtr<CefBrowser>, CefRefPtr<CefFrame> frame, int status) override {
        if (mode_ == Mode::Browser && frame->IsMain()) {
            navigation_.notify("loaded");
            if (restore_y_ && navigation_.document() && frame->GetURL() != "about:blank") {
                frame->ExecuteJavaScript(RestoreScroll(std::exchange(restore_y_, 0)), {}, 0);
            }
            if (auto cookies = CefCookieManager::GetGlobalManager(nullptr))
                cookies->FlushStore(nullptr);
        }
        if (mode_ == Mode::Sites && frame->IsMain() && !origin_.empty())
            fprintf(stderr, "CEF Complete %s (%d)\n", origin_.c_str(), status);
    }

    bool OnBeforeBrowse(CefRefPtr<CefBrowser> browser, CefRefPtr<CefFrame> frame, CefRefPtr<CefRequest> request,
                        bool gesture, bool redirect) override {
        if (mode_ == Mode::Fixture || !frame->IsMain())
            return false;
        const auto url = request->GetURL().ToString();
        if (mode_ == Mode::Browser) {
            if (closing_)
                return true;
            if (navigation_.finish_close(url))
                return true;
            if (session_.transfers.contains(browser->GetIdentifier()))
                return url != "about:blank";
            // Chromium reuses a named target without another OnBeforePopup.
            auto source = session_.Focused();
            const bool from_opener = !tab_source_ && !redirect && gesture && named_opener_ && source &&
                                     source->AcceptsInput() && source->navigation_.document() == named_opener_;
            const bool reuse = from_opener && request->GetMethod() == "POST";
            if (!Visible() && !unseen_ && !navigation_.traversing() && session_.parked.contains(navigation_.document()) &&
                !reuse && !(named_opener_ && redirect && navigation_.submitting())) {
                if (from_opener && request->GetMethod() == "GET" && Navigation::web(url))
                    source->Queue(url);
                return true;
            }
            if (tab_source_ && url != "about:blank") {
                if (!StartTab(request, url, redirect)) {
                    CefPostTask(TID_UI, base::BindOnce(&Page::Close, CefRefPtr<Page>(this)));
                    return true;
                }
            } else if (!redirect && navigation_.pending_request() >= first_form_request) {
                if (!reuse || !Navigation::web(url))
                    return true;
                navigation_.adopt(navigation_.pending_request(), url);
            }
            if (!navigation_.allow(browser, request, redirect, reuse))
                return true;
            session_.CloseInspector(navigation_.document());
            if (reuse)
                ++named_attempt_;
            CancelPointer();
            files_.cancel();
            passkeys_->cancel();
            printing_->cancel();
            permissions_->cancel();
            // The initial about:blank can arrive after the foreground challenge.
            if (url != "about:blank")
                InvalidateAuth();
            return false;
        }
        if (mode_ == Mode::Popup) {
            InvalidateAuth();
            printing_->cancel();
            return !url.starts_with("https://") && !url.starts_with("http://") && url != "about:blank";
        }
        return !url.starts_with("https://") && url != "about:blank" && !url.starts_with("blob:https://");
    }

    void Queue(const CefString &url, WindowOpenDisposition disposition = CEF_WOD_NEW_BACKGROUND_TAB) {
        if (closing_ || url.ToString().starts_with("file:"))
            return;
        if (opener_)
            return opener_->Queue(url);
        if (session_.Focused() != this || !navigation_.document())
            return;
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "queue");
        event->SetInt("document", navigation_.document());
        event->SetString("url", url);
        if (disposition == CEF_WOD_NEW_FOREGROUND_TAB || disposition == CEF_WOD_NEW_WINDOW) {
            event->SetString("destination", disposition == CEF_WOD_NEW_WINDOW ? "window" : "child");
            return SendEvent(event);
        }
        auto address = CefValue::Create();
        address->SetString(url);
        auto params = CefDictionaryValue::Create();
        params->SetString("expression", std::string(link_text_script) + "(" +
                                            CefWriteJSON(address, JSON_WRITER_DEFAULT).ToString() + ")");
        params->SetBool("returnByValue", true);
        const int method = browser_->GetHost()->ExecuteDevToolsMethod(0, "Runtime.evaluate", params);
        if (!method)
            return SendEvent(event);
        links_.emplace(method, event);
        // A busy page can delay its answer. The link matters more than its name.
        CefPostDelayedTask(TID_UI, base::BindOnce(&Page::SendLink, CefRefPtr<Page>(this), method, CefString()), 150);
    }

    void SendLink(int method, const CefString &text) {
        auto link = links_.extract(method);
        if (!link)
            return;
        link.mapped()->SetString("text", text);
        SendEvent(link.mapped());
    }

    bool OnOpenURLFromTab(CefRefPtr<CefBrowser>, CefRefPtr<CefFrame>, const CefString &url,
                          WindowOpenDisposition disposition, bool gesture) override {
        const auto address = url.ToString();
        if (address.starts_with("file:")) {
            if (drag_ && drag_->delivery && address.starts_with("file:///tmp/probe/uploads/") &&
                address.find_first_of("?#") == std::string::npos) {
                constexpr auto rules = static_cast<cef_uri_unescape_rule_t>(
                    UU_SPACES | UU_URL_SPECIAL_CHARS_EXCEPT_PATH_SEPARATORS);
                const auto path = CefURIDecode(address.substr(7), true, rules).ToString();
                if (drag_->delivery->matches(disposition, path))
                    EndDrag(DRAG_OPERATION_NONE);
            }
            return true;
        }
        if (gesture && (mode_ == Mode::Browser || opener_))
            Queue(url, disposition);
        return true;
    }

    void OnBeforeDevToolsPopup(CefRefPtr<CefBrowser>, CefWindowInfo &, CefRefPtr<CefClient> &,
                               CefBrowserSettings &, CefRefPtr<CefDictionaryValue> &, bool *) override;

    bool OnBeforePopup(CefRefPtr<CefBrowser>, CefRefPtr<CefFrame>, int popup_id, const CefString &url,
                       const CefString &name, WindowOpenDisposition, bool gesture, const CefPopupFeatures &features,
                       CefWindowInfo &window, CefRefPtr<CefClient> &client, CefBrowserSettings &settings,
                       CefRefPtr<CefDictionaryValue> &extra, bool *) override {
        if (closing_ || session_.Inspecting() || !gesture ||
            (!opener_ && (mode_ != Mode::Browser || session_.Focused() != this)))
            return true;
        if (!features.isPopup && !features.widthSet && !features.heightSet && !url.empty() && url != "about:blank") {
            if (!Navigation::web(url.ToString()) || !AcceptsInput())
                return true;
            auto page = session_.NewPage();
            page->tab_source_ = this;
            page->source_document_ = opener_ ? popup_document_ : navigation_.document();
            if (!name.empty())
                page->named_opener_ = page->source_document_;
            window.SetAsWindowless(0);
            window.shared_texture_enabled = session_.gpu != nullptr;
            extra = CefDictionaryValue::Create();
            extra->SetBool("permissions", true);
            client = page;
            return false;
        }
        if (opener_ || session_.active != this || popup_ || !navigation_.document())
            return true;
        const auto target = url.ToString();
        if (!target.empty() && target != "about:blank" && !target.starts_with("https://") &&
            !target.starts_with("http://"))
            return true;
        window.SetAsWindowless(0);
        window.shared_texture_enabled = false;
        settings.windowless_frame_rate = std::min(viewport_.fps, 60);
        CancelPointer();
        popup_id_ = popup_id;
        popup_ = new Page(session_, Mode::Popup, blocker_, nullptr);
        popup_->opener_ = this;
        popup_->opener_document_ = navigation_.document();
        popup_->initial_url_ = target;
        popup_->viewport_.fps = settings.windowless_frame_rate;
        popup_->viewport_.scale = viewport_.scale;
        popup_->viewport_.width = std::clamp(features.widthSet ? features.width : 520, 320, 1400);
        popup_->viewport_.height = std::clamp(features.heightSet ? features.height : 680, 240, 1000);
        client = popup_;
        return false;
    }

    void OnBeforePopupAborted(CefRefPtr<CefBrowser>, int popup_id) override {
        if (popup_id_ == popup_id)
            popup_ = nullptr;
    }

    void PopupEvent(const CefString &url, int print_source = 0) {
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "popup");
        if (print_source)
            event->SetInt("print_source", print_source);
        event->SetInt("document", popup_document_);
        event->SetString("url", url);
        event->SetInt("width", viewport_.width);
        event->SetInt("height", viewport_.height);
        SendEvent(event);
    }

    bool OnProcessMessageReceived(CefRefPtr<CefBrowser> browser, CefRefPtr<CefFrame> frame,
                                  CefProcessId source, CefRefPtr<CefProcessMessage> message) override {
        if (closing_ || source != PID_RENDERER)
            return false;
        if (message->GetName() == "passkey") {
            passkeys_->request(browser, PasskeyDocument(), frame, message->GetArgumentList());
            return true;
        }
        if (message->GetName() == "editor-bounds" && frame && frame->IsMain()) {
            const int doc = popup_document_ ? popup_document_ : navigation_.document();
            if (!doc)
                return true;
            auto event = CefDictionaryValue::Create();
            event->SetString("event", "editor");
            event->SetInt("document", doc);
            const auto args = message->GetArgumentList();
            if (args->GetSize() == 3) {
                const auto scale = viewport_.DeviceScale();
                event->SetInt("x", std::clamp(int(std::lround(args->GetInt(0) / scale)), 0, viewport_.width));
                event->SetInt("y", std::clamp(int(std::lround(args->GetInt(1) / scale)), 0, viewport_.height));
                event->SetInt("height", std::clamp(int(std::lround(args->GetInt(2) / scale)), 0, viewport_.height));
            }
            SendEvent(event);
            return true;
        }
        return mode_ == Mode::Browser && permissions_->request(browser, frame, message);
    }

    void OnFaviconURLChange(CefRefPtr<CefBrowser> browser, const std::vector<CefString> &urls) override {
        if (mode_ != Mode::Browser || closing_)
            return;
        CefURLParts page;
        auto main = browser->GetMainFrame();
        if (!main || !CefParseURL(main->GetURL(), page))
            return;
        auto origin = CefString(&page.origin).ToString();
        if (!origin.starts_with("https://") && !origin.starts_with("http://"))
            return;
        favicon_.clear();
        for (const auto &url : urls) {
            CefURLParts icon;
            if (url.length() > 8192 || !CefParseURL(url, icon) || icon.username.length ||
                icon.password.length || !icon.host.length)
                continue;
            const auto scheme = CefString(&icon.scheme);
            if (scheme == "https" || (scheme == "http" && CefString(&page.scheme) == "http")) {
                favicon_ = url;
                break;
            }
        }
        if (favicon_requested_ && (Visible() || unseen_))
            RequestFavicon();
    }

    void RequestFavicon() {
        favicon_requested_ = favicon_.empty();
        if (!favicon_requested_)
            browser_->GetHost()->DownloadImage(favicon_, true, 32, false, new Favicon(navigation_.document()));
    }

    bool OnCursorChange(CefRefPtr<CefBrowser>, CefCursorHandle, cef_cursor_type_t type,
                        const CefCursorInfo &) override {
        const int doc = popup_document_ ? popup_document_ : navigation_.document();
        if (closing_ || !doc)
            return false;
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "cursor");
        event->SetInt("document", doc);
        event->SetBool("hand", type == CT_HAND);
        SendEvent(event);
        return true;
    }

    void OnFullscreenModeChange(CefRefPtr<CefBrowser> browser, bool fullscreen) override {
        if (closing_)
            return;
        const auto revision = ++fullscreen_revision_;
        const int document = navigation_.document();
        if (fullscreen && (mode_ != Mode::Browser || !Visible() || !document || popup_ || session_.Inspecting()))
            return browser->GetHost()->ExitFullscreen(false);
        if (fullscreen && permissions_->share_pending()) {
            if (!CefPostTask(TID_UI, base::BindOnce(&Page::ExitBlockedFullscreen, CefRefPtr<Page>(this),
                                                    browser, document, revision)))
                browser->GetHost()->ExitFullscreen(false);
            return;
        }
        if (document) {
            auto event = CefDictionaryValue::Create();
            event->SetString("event", "fullscreen");
            event->SetInt("document", document);
            event->SetBool("fullscreen", fullscreen);
            SendEvent(event);
        }
    }

    void OnTitleChange(CefRefPtr<CefBrowser>, const CefString &title) override {
        if (mode_ == Mode::Browser && !closing_)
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
        ++session_.live;
        printing_->allow = [this] { return passkeys_->prompting() ? 0 : InteractiveDocument(); };
        if (mode_ == Mode::Browser || mode_ == Mode::Popup) {
            logins_ = new Logins;
            observer_ = browser->GetHost()->AddDevToolsMessageObserver(logins_);
            logins_->attach(browser);
            if (mode_ == Mode::Browser) {
                if (!session_.private_session) {
                    logins_->active_form = [this](int document) {
                        return session_.active == this && !session_.native && AcceptsInput() &&
                               navigation_.document() == document;
                    };
                }
                navigation_observer_ = browser->GetHost()->AddDevToolsMessageObserver(this);
                worker_observer_ = WorkerNotifications::attach(browser);
                if (tab_source_) {
                    permissions_->foreground(false);
                    HideUntilSelected();
                    const int id = browser->GetIdentifier();
                    if (id <= 0 || id >= first_form_request ||
                        !session_.provisional.emplace(first_form_request + id, this).second)
                        return Close();
                }
            }
            if (opener_) {
                if (opener_->closing_ || !opener_->browser_ || session_.active != opener_ ||
                    session_.Focused() != opener_.get()) {
                    Close();
                    return;
                }
                browser->GetHost()->NotifyScreenInfoChanged();
                browser->GetHost()->WasResized();
                opener_->logins_->enable(opener_->browser_, 0, false);
                opener_->Blur();
                popup_document_ = Navigation::next_document();
                PopupEvent("about:blank", opener_document_);
                logins_->enable(browser, popup_document_, opener_->logins_enabled_);
            }
        }
        browser->GetHost()->SetFocus(mode_ != Mode::Browser || session_.Focused() == this);
    }

    bool DoClose(CefRefPtr<CefBrowser> browser) override {
        return mode_ == Mode::Popup && !closing_ && printing_->defer_close(browser);
    }

    void OnBeforeClose(CefRefPtr<CefBrowser> browser) override {
        const bool self_closed = mode_ == Mode::Browser && !closing_;
        closing_ = true;
        session_.CloseInspector(navigation_.document());
        if (popup_)
            popup_->Close();
        CancelPointer();
        if (downloads_)
            downloads_->close();
        InvalidateAuth();
        dialogs_.cancel();
        files_.cancel();
        passkeys_->cancel();
        printing_->cancel();
        printing_->allow = nullptr;
        if (blocker_)
            CefPostTask(TID_IO, base::BindOnce(&Blocker::clear_loading_origin, blocker_, browser->GetIdentifier()));
        permissions_->document(0);
        observer_ = nullptr;
        navigation_observer_ = nullptr;
        worker_observer_ = nullptr;
        const int request = RemoveProvisional();
        if (self_closed)
            navigation_.closed(request);
        else
            navigation_.notify("released");
        browser_ = nullptr;
        if (opener_) {
            opener_->popup_ = nullptr;
            if (std::exchange(popup_document_, 0) && !session_.active->popup_)
                PopupEvent({});
            if (opener_->browser_ && !opener_->closing_ && session_.active == opener_) {
                auto host = opener_->browser_->GetHost();
                host->SetFocus(session_.Focused() == opener_.get());
                host->Invalidate(PET_VIEW);
                opener_->logins_->enable(opener_->browser_, opener_->navigation_.document(), opener_->logins_enabled_);
            }
        }
        if (audio_)
            audio_->document(0);
        session_.transfers.erase(browser->GetIdentifier());
        session_.parked.erase(navigation_.document());
        session_.Detach(this);
        if (session_.active == this) {
            if (self_closed)
                session_.ReplaceActive();
            else
                session_.Close();
        }
        if (--session_.live == 0)
            CefQuitMessageLoop();
    }

    void OnRenderProcessTerminated(CefRefPtr<CefBrowser>, TerminationStatus, int code,
                                   const CefString &reason) override {
        if (closing_)
            return;
        session_.CloseInspector(navigation_.document());
        CancelPointer();
        InvalidateAuth();
        LeaveFullscreen();
        dialogs_.cancel();
        passkeys_->cancel();
        printing_->cancel();
        fprintf(stderr, "CEF renderer terminated (%d) %s\n", code, reason.ToString().c_str());
        if (mode_ != Mode::Browser) {
            if (mode_ != Mode::Popup)
                session_.failed = true;
            return Close();
        }
        if (session_.active == this && !navigation_.document() && !navigation_.loading())
            return;
        navigation_.crashed(RemoveProvisional());
        session_.parked.erase(navigation_.document());
        if (session_.active != this) {
            session_.Detach(this);
            return Retire();
        }
        if (audio_)
            audio_->document(0);
        restore_y_ = 0;
        mouse_ = {};
        finding_ = false;
        Input("blank");
    }

    void Retire() {
        InvalidateAuth();
        dialogs_.cancel();
        passkeys_->cancel();
        printing_->cancel();
        LeaveFullscreen();
        if (closing_ || !browser_ || !downloads_->finish_before_close())
            return Close();
        // Closing the CEF browser also cancels its downloads. Keep only a blank
        // browser until the last transfer completes or the user quits.
        session_.transfers.emplace(browser_->GetIdentifier(), this);
        if (audio_) {
            audio_->mute(true);
            audio_->document(0);
        }
        permissions_->document(0);
        logins_->enable(browser_, 0, false);
        Blur();
        browser_->GetHost()->WasHidden(true);
        navigation_.notify("released");
        navigation_.blank(browser_);
    }

    void Close() {
        if (!closing_ && browser_) {
            closing_ = true;
            session_.CloseInspector(navigation_.document());
            CancelPointer();
            InvalidateAuth();
            dialogs_.cancel();
            passkeys_->cancel();
            printing_->cancel();
            EndWidget();
            files_.cancel();
            if (downloads_)
                downloads_->active = false;
            if (logins_)
                logins_->enable(browser_, 0, false);
            if (audio_)
                audio_->mute(true);
            permissions_->document(0);
            if (popup_)
                popup_->Close();
            browser_->GetHost()->CloseBrowser(true);
        }
    }

    void Input(const std::string &line) {
        if (closing_ || !browser_)
            return;
        auto host = browser_->GetHost();
        int section;
        const auto action = std::string_view(line).substr(0, line.find(' '));
        if (session_.Inspecting() && (action == "scroll" || action == "move"))
            return;
        if ((ReferenceInput(action) || action == "click") && !AcceptsInput())
            return;
        if (action == "scroll" || action == "down" || action == "key" || action == "click")
            restore_y_ = 0;
        if (mode_ == Mode::Browser && action == "popup") {
            int document, offset = 0;
            if (sscanf(line.c_str(), "popup %d %n", &document, &offset) == 1 && popup_ &&
                popup_->popup_document_ == document && offset > 0) {
                const auto input = line.substr(offset);
                if (input == "close")
                    popup_->Close();
                else
                    popup_->Input(input);
            }
        } else if (action == "resize") {
            auto viewport = viewport_;
            if (sscanf(line.c_str(), "resize %d %d %d %f", &viewport.width, &viewport.height, &viewport.fps,
                       &viewport.scale) < 2 || !ValidFrame(viewport.width, viewport.height) ||
                !std::isfinite(viewport.scale) || viewport.scale <= 0)
                return;
            viewport.fps = std::clamp(viewport.fps, 1, session_.gpu && mode_ == Mode::Browser ? 240 : 60);
            Resize(viewport);
        } else if (audio_ && (line == "mute 0" || line == "mute 1")) {
            audio_->mute(line == "mute 1");
        } else if (mode_ == Mode::Browser && (line == "theme dark" || line == "theme light")) {
            auto scheme = CefDictionaryValue::Create();
            scheme->SetString("name", "prefers-color-scheme");
            scheme->SetString("value", line.substr(6));
            auto features = CefListValue::Create();
            features->SetDictionary(0, scheme);
            auto params = CefDictionaryValue::Create();
            params->SetList("features", features);
            host->ExecuteDevToolsMethod(0, "Emulation.setEmulatedMedia", params);
        } else if (mode_ == Mode::Browser && line.starts_with("zoom ")) {
            int document, percent;
            if (sscanf(line.c_str(), "zoom %d %d", &document, &percent) == 2 &&
                document == navigation_.document() && percent >= 25 && percent <= 500)
                host->SetZoomLevel(std::log(percent / 100.) / std::log(1.2));
        } else if (mode_ == Mode::Browser && line.starts_with("find ")) {
            int document, direction, offset = 0;
            if (sscanf(line.c_str(), "find %d %d%n", &document, &direction, &offset) != 2 ||
                document != navigation_.document())
                return;
            finding_ = line.size() > size_t(offset + 1);
            if (finding_)
                host->Find(line.substr(offset + 1), direction >= 0, false, true);
            else
                host->StopFinding(true);
        } else if (mode_ == Mode::Browser && line.starts_with("download ")) {
            Downloads::start(host, line.substr(9));
        } else if (mode_ == Mode::Browser && line.starts_with("load ")) {
            if (popup_)
                popup_->Close();
            permissions_->cancel();
            int request, offset = 0;
            if (sscanf(line.c_str(), "load %d %n", &request, &offset) == 1 && request > 0) {
                InvalidateAuth();
                CancelPointer();
                printing_->cancel();
                navigation_.load(browser_, request, line.substr(offset));
            }
        } else if (mode_ == Mode::Browser && line.starts_with("desktop ")) {
            permissions_->desktop_reply(browser_, std::string_view(line).substr(8));
        } else if (mode_ == Mode::Browser && line.starts_with("permission ")) {
            permissions_->reply(browser_, std::string_view(line).substr(11));
        } else if (mode_ == Mode::Browser && line.starts_with("revoke ")) {
            permissions_->revoke(std::string_view(line).substr(7));
        } else if (mode_ == Mode::Browser && line.starts_with("capture-devices ")) {
            permissions_->capture_devices(browser_, std::string_view(line).substr(16));
        } else if (mode_ == Mode::Browser && action == "capture-stop") {
            int id;
            if (sscanf(line.c_str(), "capture-stop %d", &id) == 1)
                permissions_->stop_capture(id);
        } else if (mode_ == Mode::Browser && (line == "logins on" || line == "logins off")) {
            logins_enabled_ = line == "logins on";
            if (popup_ && popup_->browser_ && !popup_->closing_)
                popup_->logins_->enable(popup_->browser_, popup_->popup_document_, logins_enabled_);
            else
                logins_->enable(browser_, navigation_.document(), logins_enabled_);
        } else if (mode_ == Mode::Browser && line.starts_with("form-fill ")) {
            logins_->fill(browser_, navigation_.document(), std::string_view(line).substr(10), true);
        } else if (mode_ == Mode::Browser && line.starts_with("fill ")) {
            auto page = popup_ && popup_->browser_ ? popup_.get() : this;
            page->logins_->fill(page->browser_, page == this ? navigation_.document() : page->popup_document_,
                                std::string_view(line).substr(5));
        } else if (mode_ == Mode::Browser && line == "blank") {
            CancelPointer();
            InvalidateAuth();
            dialogs_.cancel();
            passkeys_->cancel();
            printing_->cancel();
            EndWidget();
            files_.cancel();
            LeaveFullscreen();
            keyboard_ = {};
            session_.Detach(this);
            if (popup_)
                popup_->Close();
            logins_->reset();
            permissions_->document(0);
            navigation_.blank(browser_);
        } else if (mode_ == Mode::Sites && line.starts_with("site https://")) {
            browser_->GetMainFrame()->LoadURL(line.substr(5));
        } else if (mode_ == Mode::Sites && line == "back" && browser_->CanGoBack()) {
            browser_->GoBack();
        } else if (mode_ == Mode::Sites && line == "forward" && browser_->CanGoForward()) {
            browser_->GoForward();
        } else if (mode_ == Mode::Sites && line == "reload") {
            browser_->Reload();
        } else if (mode_ == Mode::Sites && line.starts_with("key ")) {
            keyboard_.SiteKey(*host, line.substr(4));
        } else if ((mode_ == Mode::Browser || mode_ == Mode::Popup) && action == "edit") {
            int document, offset = 0;
            if (sscanf(line.c_str(), "edit %d %n", &document, &offset) != 1 || !offset || !document ||
                document != (opener_ ? popup_document_ : navigation_.document()))
                return;
            if (line.compare(offset, 5, "down ") == 0)
                restore_y_ = 0;
            if (std::string_view(line).substr(offset) == "blur") {
                CancelPointer();
                ReleaseAuxiliaryButtons(*host);
            }
            keyboard_.Edit(*browser_, document, line.substr(offset));
        } else if (mode_ == Mode::Browser && (action == "right" || action == "middle")) {
            int document, x, y;
            char phase[8] = {};
            unsigned modifiers = 0;
            if (sscanf(line.c_str(), "%*s %d %d %d %7s %u", &document, &x, &y, phase, &modifiers) < 3 ||
                document != navigation_.document())
                return;
            const auto button = action == "right" ? MBT_RIGHT : MBT_MIDDLE;
            // The previous installed shell shares this helper and sends a whole click without a phase.
            if (std::string_view(phase) == "down" || !*phase)
                AuxiliaryButton(*host, button, false, x, y, modifiers);
            if (std::string_view(phase) == "up" || !*phase)
                AuxiliaryButton(*host, button, true, x, y, modifiers);
        } else if (action == "click" || action == "scroll" ||
                   (mode_ != Mode::Fixture && (action == "down" || action == "up" || action == "move"))) {
            double x, y, value = 1;
            unsigned modifiers = line.ends_with(" ctrl") ? EVENTFLAG_CONTROL_DOWN : 0;
            int document = 0, id = 0, inside = 1;
            const int count = sscanf(line.c_str(), "%*s %lf %lf %lf %u %d %d %d", &x, &y, &value, &modifiers,
                                     &document, &id, &inside);
            if (count < (action == "click" || action == "move" ? 2 : 3) || !std::isfinite(x) || !std::isfinite(y))
                return;
            if (document && (document != navigation_.document() || id <= 0))
                return;
            if (action == "up" && id != press_)
                return;
            if (action == "down") {
                CancelPointer();
                press_ = id;
            }
            if (action == "up")
                press_ = 0;
            inside_ = inside;
            mouse_.x = std::lround(x);
            mouse_.y = std::lround(y);
            auto mouse = mouse_;
            mouse.modifiers |= modifiers;
            if (action == "scroll") {
                if (drag_ && (drag_->origin == DragOrigin::Files || target_.released()))
                    EndDrag();
                host->SendMouseWheelEvent(mouse, 0, std::lround(value));
                return;
            }
            if (drag_) {
                if (action == "up" && inside != 1) {
                    drag_->position = mouse;
                    if (inside == 2 && drag_->origin == DragOrigin::Page)
                        return EndDrag(DRAG_OPERATION_NONE);
                    return EndDrag();
                }
                if (action == "move" || action == "up")
                    DragMove(mouse, action == "up");
                return;
            }
            const int clicks = std::lround(value);
            host->SendMouseMoveEvent(mouse, false);
            if (action == "click" || action == "down") {
                host->SetFocus(true);
                mouse_.modifiers |= EVENTFLAG_LEFT_MOUSE_BUTTON;
                mouse.modifiers = mouse_.modifiers | modifiers;
                host->SendMouseClickEvent(mouse, MBT_LEFT, false, clicks);
            }
            if (action == "click" || action == "up") {
                mouse_.modifiers &= ~EVENTFLAG_LEFT_MOUSE_BUTTON;
                mouse.modifiers = mouse_.modifiers | modifiers;
                host->SendMouseClickEvent(mouse, MBT_LEFT, true, clicks);
                if (id)
                    DragResult(document, id, {}, DragOrigin::Page);
            }
        } else if (mode_ == Mode::Fixture && sscanf(line.c_str(), "section %d", &section) == 1 &&
                   section >= 0 && section <= 2) {
            const char *scripts[] = {"scrollTo(0,0)", "document.querySelector('#light').scrollIntoView()",
                                     "document.querySelector('#night').scrollIntoView()"};
            browser_->GetMainFrame()->ExecuteJavaScript(scripts[section], {}, 0);
        }
    }

  private:
    friend class Session;
    friend class DevTools;

    int RemoveProvisional() {
        for (auto it = session_.provisional.begin(); it != session_.provisional.end(); ++it) {
            if (it->second == this)
                return session_.provisional.extract(it).key();
        }
        return 0;
    }

    class Text final : public CefStringVisitor {
      public:
        Text(CefRefPtr<Page> page, int document, int request, int limit)
            : page_(page), document_(document), request_(request), limit_(limit) {}

        void Visit(const CefString &text) override {
            const bool current = !page_->closing_ && page_->navigation_.can_read(document_);
            auto event = CefDictionaryValue::Create();
            event->SetString("event", "text");
            event->SetInt("document", current ? document_ : 0);
            event->SetInt("request", request_);
            const size_t end = current ? CodePointPrefix(text, limit_) : 0;
            event->SetString("text", CefString(text.c_str(), end, false));
            SendEvent(event);
        }

      private:
        static size_t CodePointPrefix(const CefString &text, int limit) {
            size_t end = 0;
            for (int n = 0; n < limit && end < text.length(); ++n) {
                const auto unit = text.c_str()[end++];
                if (unit >= 0xd800 && unit <= 0xdbff && end < text.length() &&
                    text.c_str()[end] >= 0xdc00 && text.c_str()[end] <= 0xdfff)
                    ++end;
            }
            return end;
        }

        CefRefPtr<Page> page_;
        int document_, request_, limit_;
        IMPLEMENT_REFCOUNTING(Text);
    };

    void Resize(Viewport next) {
        auto host = browser_->GetHost();
        const auto previous = std::exchange(viewport_, next);
        if (previous.fps != next.fps)
            host->SetWindowlessFrameRate(next.fps);
        const bool rescaled = previous.DeviceScale() != next.DeviceScale();
        if (rescaled || previous.width != next.width || previous.height != next.height) {
            CancelPointer();
            host->NotifyScreenInfoChanged();
            host->WasResized();
        }
    }

    bool Visible() const {
        return (!session_.native && session_.active == this) || session_.companion == this || session_.reference == this;
    }

    void InvalidateAuth() {
        ++auth_revision_;
        session_.auth.reconcile();
    }

    bool Stop(int request) {
        if (!navigation_.stop(browser_, request))
            return false;
        printing_->cancel();
        InvalidateAuth();
        return true;
    }

    void Challenge(CefRefPtr<CefBrowser> browser, unsigned revision, bool proxy, const std::string &host, int port,
                   CefRefPtr<CefAuthCallback> callback) {
        if (!browser_ || closing_ || !browser_->IsSame(browser) || auth_revision_ != revision)
            return callback->Cancel();
        const int request = navigation_.pending_request();
        const int document = popup_document_ ? popup_document_ : navigation_.document();
        auto provisional = session_.provisional.find(request);
        const bool opening = provisional != session_.provisional.end() && provisional->second == this;
        if (unseen_) {
            callback->Cancel();
            if (opening) {
                session_.provisional.erase(provisional);
                auto event = CefDictionaryValue::Create();
                event->SetString("event", "preloadauth");
                event->SetInt("request", request);
                SendEvent(event);
                Retire();
            }
            return;
        }
        auto current = [page = CefRefPtr<Page>(this), request, document, revision, opening] {
            if (!page->browser_ || page->closing_ || page->auth_revision_ != revision || page->navigation_.closing() ||
                page->navigation_.pending_request() != request)
                return false;
            if (request)
                return opening || page->Visible() || page->navigation_.traversing();
            if (page->popup_document_)
                return document == page->popup_document_ && page->AcceptsInput();
            return document && page->navigation_.document() == document && page->Visible() && !page->popup_;
        };
        if (!current())
            return callback->Cancel();
        LeaveFullscreen();
        CancelPointer();
        session_.auth.open(request, document, proxy, host, port, callback, std::move(current));
    }

    void Freeze(bool freeze, int token = 0) {
        if (!browser_ || closing_)
            return;
        if (freeze && (Visible() || dialogs_.pending() || printing_->active() || downloads_->pending() ||
                       navigation_.traversing() || browser_->IsLoading() || (audio_ && audio_->playing()))) {
            navigation_.notify("awake", token);
            return;
        }
        navigation_.freeze(browser_, freeze, token);
    }

    void EndWidget() {
        if (!widget_id_)
            return;
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "widgetend");
        event->SetInt("document", widget_document_);
        event->SetInt("id", std::exchange(widget_id_, 0));
        SendEvent(event);
        widget_rect_ = {};
    }

    bool CanPaint(PaintElementType type) const {
        if (type == PET_POPUP && (!widget_id_ || widget_rect_.IsEmpty()))
            return false;
        return !closing_ && (mode_ != Mode::Browser || Visible()) &&
               !(popup_ && popup_->popup_document_) && (mode_ != Mode::Popup || popup_document_);
    }

    bool PaintHeader(PaintElementType type, int width, int height, bool accelerated) const {
        using namespace std::chrono;
        const uint64_t stamp = duration_cast<microseconds>(system_clock::now().time_since_epoch()).count();
        static_assert(std::endian::native == std::endian::little);
        const uint32_t document = popup_document_ ? popup_document_ : navigation_.document();
        const uint32_t kind = type == PET_POPUP ? 8 : mode_ == Mode::Sites ? 5 : popup_document_ ? 6 : document ? 7 : 2;
        const uint32_t header[] = {uint32_t(width), uint32_t(height), kind | (accelerated ? 0x100u : 0u), document};
        if (!fwrite(header, sizeof header, 1, stdout) || !fwrite(&stamp, sizeof stamp, 1, stdout))
            return false;
        if (type == PET_POPUP) {
            const auto &r = widget_rect_;
            const int32_t widget[] = {widget_id_, r.x, r.y, r.width, r.height};
            return fwrite(widget, sizeof widget, 1, stdout) == 1;
        }
        const uint16_t length = origin_.size();
        return mode_ != Mode::Sites || (fwrite(&length, sizeof length, 1, stdout) == 1 &&
                                       fwrite(origin_.data(), 1, length, stdout) == length);
    }

    void RefreshNavigation() {
        auto host = browser_->GetHost();
        if (auto entry = host->GetVisibleNavigationEntry())
            navigation_.title(entry->GetTitle());
    }

    int PasskeyDocument() const {
        if (mode_ != Mode::Browser || session_.private_session || session_.active != this || printing_->active())
            return 0;
        return InteractiveDocument();
    }

    bool AcceptsInput() const {
        if (closing_ || session_.Inspecting())
            return false;
        if (mode_ == Mode::Browser)
            return session_.Focused() == this && !popup_;
        if (mode_ == Mode::Popup)
            return opener_ && session_.active == opener_ && session_.Focused() == opener_.get() &&
                   opener_->popup_ == this;
        return true;
    }

    enum class DragOrigin { Page, Files };
    struct Drag {
        int id, document;
        DragOrigin origin;
        CefRefPtr<CefDragData> data;
        CefMouseEvent position;
        std::optional<DragOperation> ready;
        std::optional<FileDelivery> delivery;
        Drag(int id, int document, DragOrigin origin, CefRefPtr<CefDragData> data)
            : id(id), document(document), origin(origin), data(data) {}
    };

    bool CanDrag() const {
        return mode_ == Mode::Browser && AcceptsInput() && Visible() && !dialogs_.pending() &&
               !widget_id_ && !navigation_.closing() && !navigation_.loading() && !navigation_.traversing() &&
               navigation_.can_read(navigation_.document());
    }

    static void DragResult(int document, int id, std::optional<DragOperation> result, DragOrigin origin,
                           bool submitted = false) {
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "dragend");
        event->SetInt("document", document);
        event->SetInt("id", id);
        event->SetBool("files", origin == DragOrigin::Files);
        event->SetString("outcome", DragOutcome(result, submitted));
        SendEvent(event);
    }

    void DropFiles(int id, CefMouseEvent mouse, std::string_view json) {
        const int document = navigation_.document();
        if (session_.private_session || !CanDrag() || drag_ || press_)
            return DragResult(document, id, {}, DragOrigin::Files);
        auto value = CefParseJSON(json.data(), json.size(), JSON_PARSER_RFC);
        auto files = value ? value->GetList() : nullptr;
        if (!files || !files->GetSize())
            return DragResult(document, id, {}, DragOrigin::Files);
        auto data = CefDragData::Create();
        const auto folder = "/tmp/probe/uploads/" + std::to_string(document) + "/drop-" + std::to_string(id) + "/";
        for (size_t i = 0; i < files->GetSize(); ++i) {
            if (files->GetType(i) != VTYPE_STRING)
                return DragResult(document, id, {}, DragOrigin::Files);
            const auto path = files->GetString(i).ToString();
            const auto prefix = folder + std::to_string(i) + "/";
            if (!path.starts_with(prefix))
                return DragResult(document, id, {}, DragOrigin::Files);
            const auto name = path.substr(prefix.size());
            if (name.empty() || name == "." || name == ".." || name.find('/') != std::string::npos ||
                name.find('\0') != std::string::npos)
                return DragResult(document, id, {}, DragOrigin::Files);
            data->AddFile(path, name);
        }
        drag_.emplace(id, document, DragOrigin::Files, data);
        target_.allowed = DRAG_OPERATION_COPY;
        DragMove(mouse, true);
    }

    void CommitDrag() {
        if (drag_->origin == DragOrigin::Page)
            return EndDrag(drag_->ready);
        std::vector<CefString> paths;
        if (!CanDrag() || drag_->document != navigation_.document() ||
            !drag_->data->GetFilePaths(paths) || paths.empty())
            return EndDrag();
        const int id = drag_->id;
        drag_->ready.reset();
        drag_->delivery.emplace(paths.front().ToString());
        entry_ = DragEntry::Idle;
        auto host = browser_->GetHost();
        host->DragTargetDrop(drag_->position);
        if (!drag_ || drag_->id != id)
            return;
        if (entry_ == DragEntry::ChangedWidget)
            return EndDrag();
        const int response = host->ExecuteDevToolsMethod(0, "Page.getLayoutMetrics", nullptr);
        if (drag_ && drag_->id == id) {
            if (!response)
                return EndDrag();
            drag_->delivery->response = response;
        }
    }

    void EndDrag(std::optional<DragOperation> result = {}) {
        if (!drag_)
            return;
        auto drag = std::move(*drag_);
        drag_.reset();
        press_ = 0;
        mouse_.modifiers &= ~EVENTFLAG_LEFT_MOUSE_BUTTON;
        const bool submitted = drag.delivery && entry_ != DragEntry::ChangedWidget && result != DRAG_OPERATION_NONE;
        if (!CanDrag() || drag.document != navigation_.document())
            result.reset();
        const bool entered = target_.entered();
        target_.leave();
        if (drag.delivery)
            return DragResult(drag.document, drag.id, result, drag.origin, submitted);
        auto op = result.value_or(DRAG_OPERATION_NONE);
        auto host = browser_->GetHost();
        drag.position.modifiers &= ~EVENTFLAG_LEFT_MOUSE_BUTTON;
        if (op != DRAG_OPERATION_NONE) {
            entry_ = DragEntry::Idle;
            host->DragTargetDrop(drag.position);
            if (entry_ == DragEntry::ChangedWidget) {
                op = DRAG_OPERATION_NONE;
                result.reset();
            }
        } else if (entered) {
            host->DragTargetDragLeave();
        }
        if (drag.origin == DragOrigin::Page) {
            host->DragSourceEndedAt(drag.position.x, drag.position.y, op);
            host->DragSourceSystemDragEnded();
        }
        DragResult(drag.document, drag.id, result, drag.origin);
    }

    void CancelPointer() {
        if (drag_)
            return EndDrag();
        if (int id = std::exchange(press_, 0)) {
            mouse_.modifiers &= ~EVENTFLAG_LEFT_MOUSE_BUTTON;
            browser_->GetHost()->SendCaptureLostEvent();
            DragResult(navigation_.document(), id, {}, DragOrigin::Page);
        }
    }

    void DragTimeout(int id) {
        if (drag_ && drag_->id == id && target_.released())
            EndDrag();
    }

    void DragLeave() {
        inside_ = false;
        if (!drag_ || target_.released())
            return;
        const bool entered = target_.entered();
        target_.leave();
        if (entered)
            browser_->GetHost()->DragTargetDragLeave();
    }

    void DragMove(CefMouseEvent mouse, bool release) {
        if (target_.released())
            return;
        drag_->position = mouse;
        if (!CanDrag() || drag_->document != navigation_.document())
            return EndDrag();
        if (mouse.x < 0 || mouse.y < 0 || mouse.x >= viewport_.width || mouse.y >= viewport_.height)
            return release ? EndDrag() : DragLeave();
        auto host = browser_->GetHost();
        const int id = drag_->id;
        if (release && !CefPostDelayedTask(TID_UI, base::BindOnce(&Page::DragTimeout, CefRefPtr<Page>(this), id), 1500))
            return EndDrag();
        if (target_.defer(release))
            return;
        if (target_.enter()) {
            entry_ = DragEntry::Requested;
            host->DragTargetDragEnter(drag_->data, mouse, target_.allowed);
            entry_ = DragEntry::Idle;
            if (!drag_ || drag_->id != id)
                return;
        }
        entry_ = DragEntry::Idle;
        target_.over(release);
        host->DragTargetDragOver(mouse, target_.allowed);
        if (entry_ == DragEntry::ChangedWidget && drag_ && drag_->id == id) {
            target_.leave();
            target_.feedback(DRAG_OPERATION_NONE);
            EndDrag();
        }
    }

    void AuxiliaryButton(CefBrowserHost &host, cef_mouse_button_type_t button, bool up, int x, int y,
                         unsigned modifiers = 0) {
        const auto flag = button == MBT_RIGHT ? EVENTFLAG_RIGHT_MOUSE_BUTTON : EVENTFLAG_MIDDLE_MOUSE_BUTTON;
        const bool held = (mouse_.modifiers & flag) != 0;
        if (up != held)
            return;
        mouse_.x = x;
        mouse_.y = y;
        if (up)
            mouse_.modifiers &= ~flag;
        else
            mouse_.modifiers |= flag;
        auto mouse = mouse_;
        mouse.modifiers |= modifiers;
        host.SendMouseClickEvent(mouse, button, up, 1);
    }

    void ReleaseAuxiliaryButtons(CefBrowserHost &host) {
        for (auto button : {MBT_RIGHT, MBT_MIDDLE})
            AuxiliaryButton(host, button, true, mouse_.x, mouse_.y);
    }

    void Blur() {
        CancelPointer();
        EndWidget();
        files_.cancel();
        passkeys_->cancel();
        printing_->cancel();
        auto host = browser_->GetHost();
        ReleaseAuxiliaryButtons(*host);
        mouse_ = {};
        keyboard_.Blur(*host);
        host->SetFocus(false);
    }

    static constexpr int first_form_request = 1 << 30;

    // OnBeforePopup omits the method. The first main-frame request distinguishes GET from POST.
    bool StartTab(CefRefPtr<CefRequest> request, const std::string &url, bool redirect) {
        auto source = std::exchange(tab_source_, nullptr);
        auto parent = source->opener_ ? source->opener_.get() : source.get();
        if (redirect || !Navigation::web(url) || !source->AcceptsInput() || !source_document_ ||
            source_document_ != (source->opener_ ? source->popup_document_ : source->navigation_.document()) ||
            (source->opener_ && source->opener_document_ != parent->navigation_.document()))
            return false;
        if (request->GetMethod() == "GET")
            parent->Queue(url);
        if (request->GetMethod() != "POST")
            return false;

        const int id = first_form_request + browser_->GetIdentifier();
        navigation_.adopt(id, url);
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "formtab");
        event->SetInt("document", parent->navigation_.document());
        event->SetInt("request", id);
        event->SetString("url", url);
        SendEvent(event);
        return true;
    }

    void HideUntilSelected() {
        unseen_ = true;
        downloads_->active = false;
        if (audio_)
            audio_->mute(true);
        browser_->GetHost()->WasHidden(true);
        if (!session_.theme_.empty())
            Input(session_.theme_);
    }

    // The first showing ends the limits on a page loaded behind the one being read.
    void Seen() {
        if (!std::exchange(unseen_, false))
            return;
        if (audio_)
            audio_->mute(false);
    }

    void SchedulePicture(int delay_ms, bool loaded) {
        if (unseen_ && !closing_ && navigation_.document())
            CefPostDelayedTask(TID_UI, base::BindOnce(&Page::TakePicture, CefRefPtr<Page>(this), navigation_.document(), loaded),
                               delay_ms);
    }

    void TakePicture(int document, bool loaded) {
        if (!unseen_ || closing_ || !browser_ || picture_method_ || document != navigation_.document() ||
            (picture_document_ == document && !loaded))
            return;
        constexpr double picture_width = 560;
        auto clip = CefDictionaryValue::Create();
        clip->SetInt("x", 0);
        clip->SetInt("y", 0);
        clip->SetInt("width", viewport_.width);
        clip->SetInt("height", std::min(viewport_.height, viewport_.width * 9 / 14));
        clip->SetDouble("scale", std::min(1., picture_width / (viewport_.width * viewport_.DeviceScale())));
        auto params = CefDictionaryValue::Create();
        params->SetString("format", "jpeg");
        params->SetInt("quality", 75);
        params->SetDictionary("clip", clip);
        picture_document_ = document;
        picture_method_ = browser_->GetHost()->ExecuteDevToolsMethod(0, "Page.captureScreenshot", params);
    }

    void LeaveFullscreen(bool will_cause_resize = false) {
        if (browser_ && !closing_ && browser_->GetHost()->IsFullscreen())
            browser_->GetHost()->ExitFullscreen(will_cause_resize);
    }

    void ExitBlockedFullscreen(CefRefPtr<CefBrowser> browser, int document, uint64_t revision) {
        if (closing_ || !browser_ || !browser_->IsSame(browser) || navigation_.document() != document ||
            fullscreen_revision_ != revision)
            return;
        LeaveFullscreen();
    }

    void DocumentChanged(int previous) {
        session_.CloseInspector(previous);
        CancelPointer();
        InvalidateAuth();
        dialogs_.cancel();
        passkeys_->cancel();
        printing_->cancel();
        EndWidget();
        files_.cancel();
        LeaveFullscreen();
        keyboard_ = {};
        mouse_ = {};
        favicon_.clear();
        favicon_requested_ = false;
        const int document = navigation_.document();
        if (!previous && session_.active != this)
            provisional_document_ = document;
        if (auto page = session_.parked.extract(previous)) {
            page.key() = document;
            session_.parked.insert(std::move(page));
        }
        downloads_->active = session_.active == this;
        if (audio_)
            audio_->document(document);
        permissions_->document(document);
        logins_->reset();
        // A screenshot of the previous document may never answer.
        picture_method_ = 0;
        // Some pages never stop loading.
        SchedulePicture(6000, false);
    }

    Session &session_;
    CefRefPtr<CefBrowser> browser_;
    const Mode mode_;
    const CefRefPtr<Blocker> blocker_;
    const CefRefPtr<Audio> audio_;
    Navigation navigation_;
    uint64_t fullscreen_revision_ = 0;
    // CEF asks on IO. A navigation on UI can overtake the posted challenge.
    std::atomic_uint auth_revision_{0};
    Dialogs dialogs_;
    FileChooser files_;
    const CefRefPtr<Printing> printing_ = new Printing;
    Keyboard keyboard_;
    CefRefPtr<Passkeys> passkeys_ = new Passkeys;
    CefRefPtr<Permissions> permissions_ = new Permissions;
    const CefRefPtr<Downloads> downloads_ =
        mode_ == Mode::Browser || mode_ == Mode::Popup ? new Downloads(session_.downloads) : nullptr;
    CefRefPtr<Logins> logins_;
    CefRefPtr<CefRegistration> observer_;
    CefRefPtr<CefRegistration> worker_observer_;
    CefRefPtr<CefRegistration> navigation_observer_;
    std::string origin_;
    CefString favicon_;
    bool favicon_requested_ = false;
    CefRefPtr<Page> opener_, popup_, tab_source_;
    unsigned named_attempt_ = 0;
    int source_document_ = 0, named_opener_ = 0, popup_id_ = 0;
    PageText page_text_;
    std::map<int, CefRefPtr<CefDictionaryValue>> links_;
    bool unseen_ = false;
    int picture_method_ = 0;
    int picture_document_ = 0;
    int provisional_document_ = 0;
    int popup_document_ = 0, opener_document_ = 0;
    std::string initial_url_;
    int widget_id_ = 0, widget_document_ = 0;
    CefRect widget_rect_;
    bool logins_enabled_ = false;
    bool finding_ = false;
    CefMouseEvent mouse_;
    int press_ = 0;
    bool inside_ = false;
    std::optional<Drag> drag_;
    DragTarget target_;
    enum class DragEntry { Idle, Requested, ChangedWidget };
    DragEntry entry_ = DragEntry::Idle;
    Viewport viewport_;
    int restore_y_ = 0;
    bool closing_ = false;
    IMPLEMENT_REFCOUNTING(Page);
};

#include "devtools.h"

CefRefPtr<Page> Session::NewPage() {
    CefRefPtr<Page> page = new Page(*this, Mode::Browser, active->blocker_, active->audio_ ? new Audio : nullptr);
    page->viewport_ = active->viewport_;
    return page;
}

void Session::ReplaceActive() {
    auto blank = NewPage();
    blank->logins_enabled_ = active->logins_enabled_;
    active = blank;
    if (!blank->Create("about:blank"))
        fprintf(stderr, "Failed to create blank CEF page\n");
}

CefRefPtr<Page> Session::Take(int document) {
    if (!document)
        return nullptr;
    if (auto page = parked.extract(document))
        return page.mapped();
    // A script can navigate again before GPUI acknowledges the initial commit.
    // Only an unclaimed open can be presented by its original document ID.
    for (auto it = provisional.begin(); it != provisional.end(); ++it) {
        if (it->second->navigation_.document() == document || it->second->provisional_document_ == document)
            return provisional.extract(it).mapped();
    }
    return nullptr;
}

void Session::Refocus(bool focus_reference) {
    if (reference_focused_ == focus_reference)
        return;
    auto previous = Focused();
    reference_focused_ = focus_reference;
    auto next = Focused();
    if (previous == next)
        return;
    CheckInspector();
    if (previous && previous->browser_ && !previous->closing_)
        previous->Blur();
    if (next && next->browser_ && !next->closing_ && !next->popup_)
        next->browser_->GetHost()->SetFocus(true);
}

void Session::Detach(Page *page) {
    if (companion == page)
        companion = nullptr;
    if (reference == page) {
        Refocus(false);
        reference = nullptr;
    }
}

void Session::SetRole(CefRefPtr<Page> &role, CefRefPtr<Page> page) {
    if (role == page)
        return;
    const bool show = page && !page->Visible();
    auto old = std::exchange(role, page);
    if (old && !old->Visible() && old->browser_ && !old->closing_) {
        old->CancelPointer();
        old->LeaveFullscreen();
        old->browser_->GetHost()->WasHidden(true);
    }
    if (show) {
        page->Seen();
        page->Freeze(false);
        auto host = page->browser_->GetHost();
        host->WasHidden(false);
        host->SetFocus(false);
        host->Invalidate(PET_VIEW);
        page->RefreshNavigation();
        if (!theme_.empty())
            page->Input(theme_);
    }
}

void Session::Companion(int document) {
    if (native && document && active->navigation_.document() == document)
        return SetRole(companion, active);
    auto peer = parked.find(document);
    if (peer == parked.end() || !peer->second->browser_ || peer->second->closing_)
        return SetRole(companion, nullptr);
    SetRole(companion, peer->second);
}

void Session::Reference(int document) {
    CefRefPtr<Page> page;
    if (document) {
        page = active->navigation_.document() == document ? active : Take(document);
        if (!page || !page->browser_ || page->closing_)
            return;
        if (page != active)
            parked.emplace(page->navigation_.document(), page);
    }
    if (page != reference)
        Refocus(false);
    SetRole(reference, page);
}

void Session::Select(CefRefPtr<Page> next, int peer) {
    next->Seen();
    next->Freeze(false);
    const bool visible = next->Visible();
    native = false;
    auto previous = std::exchange(active, next);
    CheckInspector();
    if (previous->popup_)
        previous->popup_->Close();
    if (previous->navigation_.document()) {
        parked.emplace(previous->navigation_.document(), previous);
        previous->downloads_->active = false;
        previous->permissions_->foreground(false);
        previous->logins_->enable(previous->browser_, 0, false);
        if (previous.get() != Focused())
            previous->Blur();
    } else {
        previous->Retire();
    }
    active->permissions_->foreground(true);
    active->downloads_->active = true;
    if (!visible)
        active->Resize(previous->viewport_);
    Companion(peer);
    if (previous->navigation_.document() && !previous->Visible()) {
        previous->LeaveFullscreen();
        previous->browser_->GetHost()->WasHidden(true);
    }
    active->logins_enabled_ = previous->logins_enabled_;
    active->logins_->enable(active->browser_, active->navigation_.document(), active->logins_enabled_);
    auto foreground = active->browser_->GetHost();
    if (!visible)
        foreground->WasHidden(false);
    foreground->SetFocus(Focused() == active.get());
    foreground->Invalidate(PET_VIEW);
    if (!theme_.empty())
        active->Input(theme_);
}

void Session::ViewInput(std::string_view command, std::string_view args) {
    int document;
    const auto end = args.data() + args.size();
    const auto [rest, error] = std::from_chars(args.data(), end, document);
    if (error != std::errc{} || document < 0)
        return;
    if (command == "reference" && rest == end)
        return Reference(document);
    if (command == "refocus" && rest == end && !document)
        return Refocus(false);
    if (command == "viewport" && inspector_ && document == inspector_->frontend && rest != end && *rest == ' ')
        return inspector_->Resize(std::string(rest + 1, end));
    if (command == "viewport" && active->popup_ && document && active->popup_->popup_document_ == document &&
        rest != end && *rest == ' ')
        return active->popup_->Input("resize " + std::string(rest + 1, end));
    auto it = parked.find(document);
    auto page = it == parked.end() ? active : it->second;
    if (!document || page->navigation_.document() != document || !page->browser_ || page->closing_)
        return;
    if (command == "favicon" && page->unseen_)
        return page->RequestFavicon();
    if (!page->Visible())
        return;
    if (rest == end) {
        if (command == "refocus" && page == reference && !active->popup_)
            Refocus(true);
        else if (command == "favicon")
            page->RequestFavicon();
        return;
    }
    if (*rest != ' ')
        return;
    const std::string_view input(rest + 1, end);
    if (command == "viewport")
        page->Input("resize " + std::string(input));
    else if (command == "pointer" && input == "leave")
        page->DragLeave();
    else if (command == "pointer" && (input.starts_with("cancel ") || input.starts_with("commit ") ||
                                      input.starts_with("edge "))) {
        int id = 0;
        auto parsed = std::from_chars(input.data() + input.find(' ') + 1, end, id);
        if (parsed.ec != std::errc{} || parsed.ptr != end || id <= 0)
            return;
        if (input.starts_with("cancel ")) {
            if (id == page->press_ || (page->drag_ && id == page->drag_->id))
                page->CancelPointer();
        } else if (page->drag_ && page->drag_->id == id && page->drag_->ready) {
            if (input.starts_with("edge ") && page->drag_->origin == Page::DragOrigin::Page)
                page->EndDrag(DRAG_OPERATION_NONE);
            else if (input.starts_with("commit "))
                page->CommitDrag();
        }
    } else if (command == "pointer" && (input.starts_with("move ") || input.starts_with("scroll ")))
        page->Input(std::string(input));
    else if (command == "refinput" && page == reference && reference_focused_ && !active->popup_ &&
             ReferenceInput(input.substr(0, input.find(' '))))
        page->Input(std::string(input));
}

void Session::Input(std::string line) {
    if (line.starts_with("auth ")) {
        int id, offset = 0;
        if (sscanf(line.c_str(), "auth %d %n", &id, &offset) == 1 && offset)
            auth.reply(id, std::string_view(line).substr(offset));
        explicit_bzero(line.data(), line.size());
        return;
    }
    Dispatch(line);
    CheckInspector();
    auth.reconcile();
}

void Session::Dispatch(const std::string &line) {
    if (!active || active->closing_)
        return;
    if (!active->browser_ && !line.starts_with("select ") && !line.starts_with("show ") &&
        !active->Create("about:blank"))
        return;
    if (line.starts_with("devtools ")) {
        Inspection inspection;
        int offset = 0;
        if (sscanf(line.c_str(), "devtools %d %d %n", &inspection.request, &inspection.target, &offset) != 2 ||
            inspection.request <= 0 || inspection.target <= 0 || !offset)
            return;
        const auto action = std::string_view(line).substr(offset);
        if (action == "close") {
            if (reopen_ && reopen_->Matches(inspection))
                reopen_.reset();
            if (inspector_ && inspector_->inspection.Matches(inspection))
                inspector_->Close();
            return;
        }
        if (action != "open") {
            int length = 0;
            if (!action.starts_with("open ") ||
                sscanf(line.c_str() + offset, "open %d %d%n", &inspection.point.x, &inspection.point.y, &length) != 2 ||
                size_t(length) != action.size())
                return;
        }
        if (!inspector_ || !inspector_->inspection.Matches(inspection))
            Inspect(inspection);
        return;
    }
    if (line.starts_with("devtools-input ")) {
        if (inspector_)
            inspector_->Input(line);
        return;
    }
    if (line.starts_with("theme ")) {
        theme_ = line;
        if (companion)
            companion->Input(line);
        if (reference && reference != active && reference != companion)
            reference->Input(line);
    }
    uint32_t download;
    if (sscanf(line.c_str(), "cancel-download %u", &download) == 1)
        return Downloads::cancel(downloads, download);
    int document, request, muted, offset = 0;
    if (sscanf(line.c_str(), "clear-data %d %n", &request, &offset) == 1 && request > 0) {
        clearing = new BrowsingData(live, request);
        return clearing->start(std::string_view(line).substr(offset));
    }
    int flush;
    if (sscanf(line.c_str(), "cookies %d %d %n", &request, &flush, &offset) == 2 && request > 0) {
        CefRefPtr<ImportCookies> job = new ImportCookies(request, flush != 0);
        return job->write(std::string_view(line).substr(offset));
    }
    if (sscanf(line.c_str(), "dialog %d %d %n", &document, &request, &offset) == 2 && offset > 0) {
        auto it = parked.find(document);
        auto page = it == parked.end() ? active : it->second;
        if (active->popup_ && active->popup_->popup_document_ == document)
            page = active->popup_;
        page->dialogs_.reply(document, request, std::string_view(line).substr(offset), page->navigation_);
        return;
    }
    if (sscanf(line.c_str(), "print %d", &document) == 1) {
        auto page = Focused();
        if (page == active.get() && page && page->popup_)
            page = page->popup_.get();
        if (document > 0 && page && page->browser_ && !page->passkeys_->prompting() &&
            page->InteractiveDocument() == document) {
            page->CancelPointer();
            page->LeaveFullscreen();
            page->printing_->request(page->browser_->GetHost());
        }
        return;
    }
    if (sscanf(line.c_str(), "print-reply %d %d %n", &document, &request, &offset) == 2 && offset > 0) {
        auto page = active;
        if (active->popup_ && active->popup_->popup_document_ == document)
            page = active->popup_;
        else if (reference && reference->navigation_.document() == document)
            page = reference;
        else if (auto it = parked.find(document); it != parked.end())
            page = it->second;
        if (page->browser_)
            page->printing_->reply(document, request, std::string_view(line).substr(offset));
        return;
    }
    if (sscanf(line.c_str(), "passkey-reply %d %d %n", &document, &request, &offset) == 2 && offset > 0) {
        active->passkeys_->reply(active->browser_, active->PasskeyDocument(), document, request,
                                 std::string_view(line).substr(offset));
        return;
    }
    if (sscanf(line.c_str(), "share-reply %d %d %n", &document, &request, &offset) == 2 && offset > 0) {
        auto page = active;
        if (reference && reference->navigation_.document() == document)
            page = reference;
        else if (auto it = parked.find(document); it != parked.end())
            page = it->second;
        if (page->browser_ && !page->closing_)
            page->permissions_->share_reply(document, request, std::string_view(line).substr(offset));
        return;
    }
    if (sscanf(line.c_str(), "ask-close %d %d", &request, &document) == 2) {
        auto it = parked.find(document);
        auto page = it == parked.end() ? active : it->second;
        // A dialog stops the page's scripts, so it could not answer.
        if (!page->browser_ || page->closing_ || page->navigation_.document() != document || page->dialogs_.pending())
            return Navigation::closable(request);
        page->printing_->cancel();
        page->Freeze(false);
        page->navigation_.ask_close(page->browser_, request);
        return;
    }
    CefMouseEvent position;
    if (sscanf(line.c_str(), "drop %d %d %d %d %n", &document, &request, &position.x, &position.y, &offset) == 4 &&
        offset && document > 0 && request > 0) {
        auto page = Focused();
        if (!page || Inspecting() || page->navigation_.document() != document)
            return Page::DragResult(document, request, {}, Page::DragOrigin::Files);
        return page->DropFiles(request, position, std::string_view(line).substr(offset));
    }
    if (sscanf(line.c_str(), "files %d %d %n", &document, &request, &offset) == 2) {
        auto page = Focused();
        if (page && page->AcceptsInput() && page->navigation_.document() == document)
            page->files_.reply(document, request, std::string_view(line).substr(offset));
        return;
    }
    if (sscanf(line.c_str(), "exit-fullscreen %d", &document) == 1) {
        auto it = parked.find(document);
        auto page = it == parked.end() ? active : it->second;
        if (page->navigation_.document() == document)
            page->LeaveFullscreen(true);
        return;
    }
    if (sscanf(line.c_str(), "save-text %d %d", &document, &request) == 2) {
        auto it = parked.find(document);
        auto page = it == parked.end() ? active : it->second;
        if (page->browser_ && !page->closing_ && page->Visible() && page->navigation_.can_read(document))
            page->page_text_.read(page->browser_, document, request);
        return;
    }
    int limit;
    if (sscanf(line.c_str(), "page-text %d %d %d", &document, &request, &limit) == 3) {
        auto it = parked.find(document);
        auto page = it == parked.end() ? active : it->second;
        auto visitor = CefRefPtr<Page::Text>(new Page::Text(page, document, request, limit));
        if (page->browser_ && !page->closing_ && page->navigation_.can_read(document)) {
            if (auto frame = page->browser_->GetMainFrame())
                return frame->GetText(visitor);
        }
        visitor->Visit({});
        return;
    }
    if (sscanf(line.c_str(), "prune %d", &document) == 1) {
        auto it = parked.find(document);
        auto page = it == parked.end() ? active : it->second;
        if (page->browser_ && !page->closing_ && page->navigation_.document() == document)
            page->browser_->GetHost()->ExecuteDevToolsMethod(0, "Page.resetNavigationHistory", nullptr);
        return;
    }
    const bool freeze = sscanf(line.c_str(), "freeze %d %d", &document, &request) == 2;
    if (freeze || sscanf(line.c_str(), "thaw %d", &document) == 1) {
        if (auto it = parked.find(document); it != parked.end())
            it->second->Freeze(freeze, freeze ? request : 0);
        return;
    }
    if (sscanf(line.c_str(), "discard %d", &document) == 1) {
        if (auto page = Take(document)) {
            Detach(page.get());
            page->Retire();
        } else if (active->navigation_.document() == document) {
            if (active->audio_)
                active->audio_->document(0);
            active->Input("blank");
        }
        return;
    }
    if (sscanf(line.c_str(), "desktop %d", &document) == 1 ||
        sscanf(line.c_str(), "capture-devices %d", &document) == 1) {
        auto parked_page = parked.find(document);
        auto page = parked_page == parked.end() ? active : parked_page->second;
        if (page->browser_ && !page->closing_ && page->navigation_.document() == document)
            page->Input(line);
        return;
    }
    if (line.starts_with("revoke ") || line.starts_with("capture-stop ")) {
        for (auto &[id, page] : parked)
            page->Input(line);
        active->Input(line);
        return;
    }
    if (sscanf(line.c_str(), "mute %d %d", &document, &muted) == 2) {
        auto player = parked.find(document);
        auto page = player == parked.end() ? active : player->second;
        if (page->audio_ && page->navigation_.document() == document)
            page->audio_->mute(muted != 0);
        return;
    }
    if (active->mode_ != Mode::Browser)
        return active->Input(line);
    if (sscanf(line.c_str(), "native %d", &document) == 1) {
        native = true;
        if (active->popup_)
            active->popup_->Close();
        active->Blur();
        active->permissions_->foreground(false);
        active->downloads_->active = false;
        active->logins_->enable(active->browser_, 0, false);
        Companion(document);
        if (!active->Visible())
            active->browser_->GetHost()->WasHidden(true);
        return;
    }
    if (sscanf(line.c_str(), "companion %d", &document) == 1)
        return Companion(document);
    const auto command = std::string_view(line).substr(0, line.find(' '));
    if (command.size() < line.size() &&
        (command == "reference" || command == "refocus" || command == "refinput" ||
         command == "pointer" || command == "viewport" || command == "favicon"))
        return ViewInput(command, std::string_view(line).substr(command.size() + 1));
    int peer = 0;
    if (sscanf(line.c_str(), "present %d %d", &document, &peer) == 2) {
        if (peer != (companion ? companion->navigation_.document() : 0) || document == peer)
            return;
        if (auto page = Take(document); page && page->browser_ && !page->closing_) {
            if (companion && page != reference)
                page->Resize(companion->viewport_);
            document = page->navigation_.document();
            parked.emplace(document, page);
            Companion(document);
        }
        return;
    }
    if (int count = sscanf(line.c_str(), "show %d %d", &document, &peer); count >= 1) {
        if (auto page = Take(document); page && page->browser_ && !page->closing_) {
            Select(page, peer);
        } else if (document && active->navigation_.document() == document) {
            if (std::exchange(native, false)) {
                active->permissions_->foreground(true);
                active->downloads_->active = true;
                active->logins_->enable(active->browser_, document, active->logins_enabled_);
                auto host = active->browser_->GetHost();
                host->WasHidden(false);
                host->SetFocus(Focused() == active.get());
                host->Invalidate(PET_VIEW);
            }
            if (count == 2)
                Companion(peer);
            active->logins_->inspect(active->browser_, document);
        } else {
            return;
        }
        return active->RefreshNavigation();
    }
    if (line == "stop" || (sscanf(line.c_str(), "stop %d", &request) == 1 && request > 0)) {
        if (line == "stop") {
            request = 0;
            for (auto &[id, page] : std::exchange(provisional, {}))
                page->Retire();
        } else if (auto page = provisional.extract(request)) {
            return page.mapped()->Retire();
        }
        for (auto &[id, page] : parked)
            page->Stop(request);
        if (active->Stop(request) || !request)
            active->logins_->inspect(active->browser_, active->navigation_.document());
        return;
    }
    int entry, consent;
    if (sscanf(line.c_str(), "traverse %d %d %d %d", &request, &document, &entry, &consent) == 4 &&
        request > 0 && entry > 0) {
        auto page = active;
        if (auto it = parked.find(document); it != parked.end())
            page = it->second;
        if (!page->browser_ || page->closing_ || page->navigation_.document() != document) {
            Navigation::reject(request, ERR_FAILED);
            return;
        }
        page->Freeze(false);
        page->InvalidateAuth();
        page->CancelPointer();
        page->printing_->cancel();
        page->navigation_.traverse(page->browser_, request, entry, consent == 1);
        return;
    }
    if (sscanf(line.c_str(), "select %d %d", &request, &document) == 2 && request > 0) {
        auto it = parked.find(document);
        auto page = it == parked.end() ? active : it->second;
        if (!document || !page->browser_ || page->closing_ || page->navigation_.document() != document) {
            Navigation::reject(request, ERR_FAILED);
            return;
        }
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "selected");
        event->SetInt("request", request);
        event->SetInt("document", document);
        event->SetString("url", page->browser_->GetMainFrame()->GetURL());
        SendEvent(event);
        return;
    }
    if (sscanf(line.c_str(), "park %d", &document) == 1) {
        if (auto page = Take(document); page && page->browser_ && !page->closing_)
            parked.emplace(page->navigation_.document(), page);
        return;
    }
    if (sscanf(line.c_str(), "claim %d", &request) == 1) {
        if (auto it = provisional.find(request); it != provisional.end()) {
            it->second->Seen();
            it->second->downloads_->active = true;
        }
        return;
    }
    int scroll;
    if ((command == "reload" || command == "hard-reload") &&
        sscanf(line.c_str(), "%*s %d %d %d %n", &request, &document, &scroll, &offset) == 3 && request > 0) {
        const bool hard = command == "hard-reload";
        auto page = hard ? Focused() : active.get();
        if (!page || !page->browser_ || page->closing_ || page->navigation_.document() != document)
            return Navigation::reject(request, ERR_FAILED);
        page->restore_y_ = scroll;
        page->CancelPointer();
        page->InvalidateAuth();
        page->printing_->cancel();
        page->navigation_.load(page->browser_, request, line.substr(offset),
                               hard ? Navigation::LoadMode::HardReload : Navigation::LoadMode::Reload);
        return;
    }
    const bool unseen = sscanf(line.c_str(), "preload %d %n", &request, &offset) == 1;
    if (unseen)
        scroll = 0;
    else if (sscanf(line.c_str(), "open %d %d %n", &request, &scroll, &offset) != 2)
        return active->Input(line);
    if (request <= 0)
        return;

    if (provisional.contains(request))
        return;
    auto page = NewPage();
    provisional.emplace(request, page);
    page->permissions_->foreground(false);
    if (!page->Create("about:blank")) {
        provisional.erase(request);
        Navigation::reject(request, ERR_FAILED);
        return;
    }
    if (unseen)
        page->HideUntilSelected();
    page->restore_y_ = scroll;
    if (!page->navigation_.load(page->browser_, request, line.substr(offset))) {
        provisional.erase(request);
        page->Close();
    }
}

void Session::Close() {
    reopen_.reset();
    if (auto tools = std::exchange(inspector_, nullptr))
        tools->Close();
    if (clearing)
        clearing->finish(false);
    for (auto &[id, page] : std::exchange(provisional, {}))
        page->Close();
    companion = reference = nullptr;
    reference_focused_ = false;
    for (auto &[id, page] : std::exchange(parked, {}))
        page->Close();
    for (auto &[id, transfer] : std::exchange(transfers, {}))
        transfer->Close();
    if (active)
        active->Close();
}

int RunBrowser(const CefMainArgs &args, std::string_view mode) {
    const bool check_textures = mode == "--check-textures";
    constexpr std::string_view prefix = "--sites=";
    const bool private_session = mode == "--private";
    const bool browser = mode == "--canopy" || private_session;
    const auto kind = browser                    ? Mode::Browser
                      : mode.starts_with(prefix) ? Mode::Sites
                                                 : Mode::Fixture;
    const std::string start = kind == Mode::Sites     ? std::string(mode.substr(prefix.size()))
                              : kind == Mode::Browser ? "about:blank"
                                                      : "file:///tmp/fixture.html";
    const bool importing = mode == "--import-gtk";
    CefSettings settings;
    settings.windowless_rendering_enabled = true;
    CefString(&settings.root_cache_path) = "/tmp/probe/profile";
    // The global context also serves popups, cookie flushes and permission settings.
    // In a private helper it has no cache path and the sandbox mounts no web profile.
    if (mode == "--canopy" || importing || mode == "--import-storage") {
        CefString(&settings.cache_path) = "/tmp/probe/profile";
        settings.persist_session_cookies = true;
    }
    settings.log_severity = private_session ? LOGSEVERITY_DISABLE : LOGSEVERITY_WARNING;
    const bool gpu = FrameRequest::Inherit() && !check_textures && (kind == Mode::Browser || kind == Mode::Fixture);
    const bool filtering = kind == Mode::Browser && Blocker::inherit();
    auto audio = kind == Mode::Browser ? Audio::inherit() : nullptr;
    if (kind == Mode::Browser) {
        Capture::inherit();
        Printing::inherit();
        ScreenShare::inherit();
    }
    if (!CefInitialize(args, settings, nullptr, nullptr))
        return CefGetExitCode();
    if (mode == "--import-storage") {
        const bool ok = GtkStorage::run();
        CefShutdown();
        return ok ? 0 : 1;
    }
    if (importing) {
        const bool ok = gtk_cookies::run();
        CefShutdown();
        return ok ? 0 : 1;
    }
    auto blocker = filtering ? Blocker::start() : nullptr;
    CefRefPtr<Session> session = new Session(private_session);
    if (gpu)
        session->gpu = GpuFrames::Create();
    auto &page = session->active;
    page = new Page(*session, kind, blocker, audio);
    int result = 0;
    if (!page->Create(start, check_textures)) {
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
        std::jthread reader([session](std::stop_token stop) {
            setvbuf(stdin, nullptr, _IONBF, 0);
            pollfd input{fileno(stdin), POLLIN, 0};
            std::string line;
            while (!stop.stop_requested()) {
                int ready = poll(&input, 1, 100);
                if (ready == 0 || (ready < 0 && errno == EINTR))
                    continue;
                if (ready < 0 || !std::getline(std::cin, line)) {
                    CefPostTask(TID_UI, base::BindOnce(&Session::Close, session));
                    return;
                }
                CefPostTask(TID_UI, base::BindOnce(&Session::Input, session, std::move(line)));
            }
        });
        CefRunMessageLoop();
    }
    if (session->failed)
        result = 1;
    if (blocker)
        blocker->stop();
    session = nullptr;
    blocker = nullptr;
    CefShutdown();
    fprintf(stderr, "CEF shutdown complete\n");
    return result;
}
} // namespace

int main(int argc, char **argv) {
    CefMainArgs args(argc, argv);
    const int subprocess = CefExecuteProcess(args, new PermissionRenderer, nullptr);
    // Chromium can reset the Linux stack guard after forking. Finish a child
    // here, without returning through the pre-fork main frame.
    if (subprocess >= 0)
        std::exit(subprocess);
    return RunBrowser(args, argc > 1 ? argv[1] : "");
}
