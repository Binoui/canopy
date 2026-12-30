#pragma once

#include "include/cef_app.h"
#include "desktop.h"
#include "capture.h"
#include "capture_renderer.h"
#include "navigation.h"
#include "screen_share.h"
#include "passkeys.h"
#include <algorithm>
#include <functional>
#include <vector>
#include <map>
#include <utility>

class Permissions final : public CefPermissionHandler {
    struct Kind {
        uint32_t mask;
        const char *name;
        cef_content_setting_types_t setting;
    };
    static constexpr Kind kinds[] = {
        {CEF_PERMISSION_TYPE_CAMERA_STREAM, "camera", CEF_CONTENT_SETTING_TYPE_MEDIASTREAM_CAMERA},
        {CEF_PERMISSION_TYPE_MIC_STREAM, "microphone", CEF_CONTENT_SETTING_TYPE_MEDIASTREAM_MIC},
        {CEF_PERMISSION_TYPE_GEOLOCATION, "geolocation", CEF_CONTENT_SETTING_TYPE_GEOLOCATION},
        {CEF_PERMISSION_TYPE_NOTIFICATIONS, "notifications", CEF_CONTENT_SETTING_TYPE_NOTIFICATIONS},
        {CEF_PERMISSION_TYPE_CLIPBOARD, "clipboard", CEF_CONTENT_SETTING_TYPE_CLIPBOARD_READ_WRITE},
        {CEF_PERMISSION_TYPE_POINTER_LOCK, "pointer-lock", CEF_CONTENT_SETTING_TYPE_POINTER_LOCK},
        {CEF_PERMISSION_TYPE_PROTECTED_MEDIA_IDENTIFIER, "media-key-system",
         CEF_CONTENT_SETTING_TYPE_PROTECTED_MEDIA_IDENTIFIER},
    };
    static constexpr uint32_t both = CEF_PERMISSION_TYPE_CAMERA_STREAM | CEF_PERMISSION_TYPE_MIC_STREAM;
    using Answer = std::function<void(cef_permission_request_result_t)>;
    struct Request {
        int id;
        std::string origin;
        uint32_t mask;
        std::optional<uint64_t> prompt;
        Answer answer;
    };
    std::optional<Request> pending_;
    CefRefPtr<Capture> capture_ = new Capture;
    CefRefPtr<ScreenShare> share_ = new ScreenShare;
    int request_id_ = 0;
    CefRefPtr<CefFrame> desktop_frame_;
    int document_ = 0;
    bool foreground_ = true;
    std::map<std::string, uint32_t> temporary_;

    static std::string origin(const CefString &url) {
        CefURLParts parts;
        if (!CefParseURL(url, parts))
            return {};
        auto site = CefString(&parts.origin).ToString();
        if (site.ends_with('/'))
            site.pop_back();
        return site.starts_with("https://") || site.starts_with("http://") ? site : "";
    }

    static bool current_frame(CefRefPtr<CefBrowser> browser, CefRefPtr<CefFrame> frame) {
        auto main = browser->GetMainFrame();
        return frame && frame->IsValid() && frame->IsMain() && !browser->IsPopup() && main &&
               frame->GetIdentifier() == main->GetIdentifier();
    }

    static std::string main_origin(CefRefPtr<CefBrowser> browser) {
        auto frame = browser->GetMainFrame();
        return frame && frame->IsValid() && !browser->IsPopup() ? origin(frame->GetURL()) : "";
    }

    static void clear(const std::string &site, uint32_t mask) {
        auto context = CefRequestContext::GetGlobalContext();
        for (auto kind : kinds) {
            if (mask & kind.mask)
                context->SetContentSetting(site, site, kind.setting, CEF_CONTENT_SETTING_VALUE_DEFAULT);
        }
        if (mask & CEF_PERMISSION_TYPE_GEOLOCATION)
            context->SetWebsiteSetting(site, site, CEF_CONTENT_SETTING_TYPE_GEOLOCATION_WITH_OPTIONS,
                                       nullptr);
    }

    bool ask(CefRefPtr<CefBrowser> browser, const CefString &url, uint32_t mask,
             std::optional<uint64_t> prompt, Answer answer, const CefString &capture = {}) {
        const auto site = origin(url);
        const char *name = mask == both ? "camera-and-microphone" : nullptr;
        for (auto kind : kinds) {
            if (kind.mask == mask)
                name = kind.name;
        }
        if (!foreground_ || !document_ || !name || pending_ || share_->pending() || site.empty() || site != main_origin(browser)) {
            answer(!name ? CEF_PERMISSION_RESULT_DENY : CEF_PERMISSION_RESULT_DISMISS);
            return true;
        }
        static int next_id = 0;
        request_id_ = ++next_id;
        pending_ = Request{request_id_, site, mask, prompt, std::move(answer)};
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "permission");
        event->SetInt("id", pending_->id);
        event->SetInt("document", document_);
        event->SetString("origin", site);
        event->SetString("kind", name);
        if (!capture.empty())
            event->SetString("capture", capture);
        SendEvent(event);
        return true;
    }

    Request take(bool accepted) {
        auto request = std::move(*pending_);
        pending_.reset();
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "permissionend");
        event->SetInt("id", request.id);
        event->SetBool("answered", accepted);
        SendEvent(event);
        return request;
    }

  public:
    bool request(CefRefPtr<CefBrowser> browser, CefRefPtr<CefFrame> frame,
                 CefRefPtr<CefProcessMessage> message) {
        if (message->GetName() != "permission" && message->GetName() != "desktop")
            return false;
        if (!current_frame(browser, frame))
            return true;
        auto data = message->GetArgumentList();
        if (message->GetName() == "desktop") {
            if (document_)
                desktop_frame_ = frame;
            Desktop::request(document_, main_origin(browser), data);
            return true;
        }
        const int id = data->GetInt(0);
        const auto site = data->GetString(1).ToString();
        const auto name = data->GetString(2);
        if (name == "capture-ack" || name == "capture-stop") {
            capture_->control(frame, id, data->GetBool(3), name == "capture-stop");
            return true;
        }
        if (name == "display-ack" || name == "display-stop") {
            share_->control(frame, id, name == "display-stop");
            return true;
        }
        if (name == "display") {
            const bool allowed = foreground_ && document_ && !pending_ && !site.empty() && site == main_origin(browser);
            share_->request(frame, document_, site, id, data->GetString(3), allowed);
            return true;
        }
        if (name == "capture-devices") {
            if (document_ && id > 0 && !site.empty() && site == main_origin(browser))
                Capture::enumerate(document_, site, id);
            return true;
        }
        if (name == "capture") {
            const uint32_t mask = (data->GetBool(3) ? CEF_PERMISSION_TYPE_CAMERA_STREAM : 0) |
                                  (data->GetBool(4) ? CEF_PERMISSION_TYPE_MIC_STREAM : 0);
            const auto settings = data->GetString(5);
            if (!mask || site.empty() || origin(site) != site || settings.empty() || settings.length() > 1024 ||
                !capture_->available(frame, id, mask))
                return true;
            return ask(browser, site, mask, std::nullopt, [this, frame, site, id, mask](auto result) {
                capture_->answer(frame, site, id, request_id_, mask, result == CEF_PERMISSION_RESULT_ACCEPT);
            }, settings);
        }
        for (auto kind : kinds) {
            if (name != kind.name ||
                (name != "notifications" && name != "geolocation" && name != "clipboard"))
                continue;
            if (site.empty() || origin(site) != site)
                return true;
            return ask(browser, site, kind.mask, std::nullopt, [frame, site, kind, id](auto result) {
                if (!frame->IsValid())
                    return;
                const bool allow = result == CEF_PERMISSION_RESULT_ACCEPT;
                if (allow || result == CEF_PERMISSION_RESULT_DENY)
                    CefRequestContext::GetGlobalContext()->SetContentSetting(
                        site, site, kind.setting,
                        allow ? CEF_CONTENT_SETTING_VALUE_ALLOW : CEF_CONTENT_SETTING_VALUE_BLOCK);
                auto reply = CefProcessMessage::Create("permission");
                reply->GetArgumentList()->SetInt(0, id);
                reply->GetArgumentList()->SetBool(1, allow);
                frame->SendProcessMessage(PID_RENDERER, reply);
            });
        }
        return true;
    }

    void cancel() {
        share_->cancel();
        if (pending_)
            take(false).answer(CEF_PERMISSION_RESULT_DISMISS);
    }

    void foreground(bool visible) {
        foreground_ = visible;
        if (!visible)
            cancel();
    }

    void capture_devices(CefRefPtr<CefBrowser> browser, std::string_view input) {
        Capture::devices(browser, document_, main_origin(browser), input);
    }

    void stop_capture(int id) { capture_->stop(id); }

    bool share_pending() const { return share_->pending(); }

    void share_reply(int document, int id, std::string_view input) { share_->reply(document, id, input); }

    void desktop_reply(CefRefPtr<CefBrowser> browser, std::string_view input) {
        Desktop::reply(browser, document_, main_origin(browser), input);
    }

    void document(int document) {
        if (document && document_ == document)
            return;
        capture_->stop();
        share_->stop();
        if (desktop_frame_ && document_) {
            if (!document && desktop_frame_->IsValid())
                desktop_frame_->SendProcessMessage(PID_RENDERER, CefProcessMessage::Create("desktop"));
            desktop_frame_ = nullptr;
        }
        if (document_) {
            auto event = CefDictionaryValue::Create();
            event->SetString("event", "desktopend");
            event->SetInt("document", document_);
            SendEvent(event);
        }

        document_ = 0;
        cancel();
        for (const auto &[site, mask] : temporary_)
            clear(site, mask);
        temporary_.clear();
        document_ = document;
    }

    void reply(CefRefPtr<CefBrowser> browser, std::string_view input) {
        if (!pending_)
            return;
        if (input == std::to_string(pending_->id) + " cancel") {
            cancel();
            return;
        }
        const auto key =
            std::to_string(pending_->id) + " " + std::to_string(document_) + " " + pending_->origin + " ";
        if (!input.starts_with(key))
            return;
        input.remove_prefix(key.size());
        bool once = input.starts_with("once ");
        if (once)
            input.remove_prefix(5);
        if ((input != "allow" && input != "deny") || pending_->origin != main_origin(browser)) {
            cancel();
            return;
        }
        auto request = take(true);
        if (once)
            temporary_[request.origin] |= request.mask;
        request.answer(input == "allow" ? CEF_PERMISSION_RESULT_ACCEPT : CEF_PERMISSION_RESULT_DENY);
    }

    void revoke(std::string_view input) {
        auto space = input.find(' ');
        if (space == input.npos)
            return;
        auto site = origin(std::string(input.substr(space + 1)));
        if (site.empty() || site != input.substr(space + 1))
            return;
        for (auto kind : kinds) {
            if (kind.name == input.substr(0, space)) {
                if (pending_ && pending_->origin == site && (pending_->mask & kind.mask))
                    cancel();
                capture_->revoke(site, kind.mask);
                clear(site, kind.mask);
            }
        }
    }

    bool OnShowPermissionPrompt(CefRefPtr<CefBrowser> browser, uint64_t id, const CefString &url,
                                uint32_t mask, CefRefPtr<CefPermissionPromptCallback> callback) override {
        if (mask & both) {
            callback->Continue(CEF_PERMISSION_RESULT_DENY);
            return true;
        }
        return ask(browser, url, mask, id, [callback](auto result) { callback->Continue(result); });
    }

    void OnDismissPermissionPrompt(CefRefPtr<CefBrowser>, uint64_t id,
                                   cef_permission_request_result_t) override {
        if (pending_ && pending_->prompt == id)
            take(false);
    }

    bool OnRequestMediaAccessPermission(CefRefPtr<CefBrowser>, CefRefPtr<CefFrame>, const CefString &,
                                        uint32_t, CefRefPtr<CefMediaAccessCallback> callback) override {
        callback->Cancel();
        return true;
    }

    IMPLEMENT_REFCOUNTING(Permissions);
};

// Chromium rejects requests on a headless screen before calling OnShowPermissionPrompt.
// Ask before invoking the native API so Chromium can check the approved site setting.
class PageBindings final : public CefV8Handler {
    Desktop desktop_;
    CefRefPtr<PasskeyRenderer> passkeys_ = new PasskeyRenderer;
    CefRefPtr<CaptureRenderer> capture_ = new CaptureRenderer;
    int serial_ = 0;
    CefRefPtr<CefV8Context> context_;
    CefRefPtr<CefV8Value> promise_;

  public:
    void install(CefRefPtr<CefV8Context> context) {
        passkeys_->reset();
        passkeys_ = new PasskeyRenderer;
        passkeys_->install(context);
        capture_->install(context);
        desktop_.install(context, this);
        CefRefPtr<CefV8Value> install;
        CefRefPtr<CefV8Exception> error;
        if (context->Eval(R"js((ask => {
            if (!isSecureContext || self !== top || self.origin !== location.origin ||
                !/^https?:$/.test(location.protocol)) return;
            const origin = self.origin;
            const clipboard = navigator.clipboard;
            for (const name of ['read', 'readText']) {
                if (!clipboard?.[name]) continue;
                const read = clipboard[name].bind(clipboard);
                clipboard[name] = async (...args) => {
                    if (!await ask(origin, 'clipboard'))
                        throw new DOMException('Clipboard access denied', 'NotAllowedError');
                    return read(...args);
                };
            }
        }))js",
                          {}, 1, install, error) &&
            install->IsFunction())
            install->ExecuteFunction(nullptr, {CefV8Value::CreateFunction("ask", this)});
    }

    bool Execute(const CefString &name, CefRefPtr<CefV8Value>, const CefV8ValueList &args,
                 CefRefPtr<CefV8Value> &result, CefString &) override {
        if (name == "desktop")
            return desktop_.send(args, result);
        result = CefV8Value::CreatePromise();
        auto context = CefV8Context::GetCurrentContext();
        if (promise_ || args.size() != 2 || !context->GetFrame()->IsMain()) {
            result->ResolvePromise(CefV8Value::CreateBool(false));
            return true;
        }
        promise_ = result;
        context_ = context;
        auto message = CefProcessMessage::Create("permission");
        auto data = message->GetArgumentList();
        data->SetInt(0, ++serial_);
        data->SetString(1, args[0]->GetStringValue());
        data->SetString(2, args[1]->GetStringValue());
        context->GetFrame()->SendProcessMessage(PID_BROWSER, message);
        return true;
    }

    void release(CefRefPtr<CefV8Context> context) {
        passkeys_->release(context);
        capture_->release(context);
        desktop_.release(context);
        if (context_ && context->IsSame(context_)) {
            context_ = nullptr;
            promise_ = nullptr;
        }
    }

    bool receive(CefRefPtr<CefFrame> frame, CefRefPtr<CefProcessMessage> message) {
        if (message->GetName() == "desktop")
            return desktop_.receive(frame, message->GetArgumentList());
        if (message->GetName() == "passkey") {
            passkeys_->receive(frame, message->GetArgumentList());
            return true;
        }
        if (message->GetName() == "capture")
            return capture_->receive(frame, message->GetArgumentList());
        if (message->GetName() != "permission")
            return false;
        auto data = message->GetArgumentList();
        if (promise_ && serial_ == data->GetInt(0) && frame->IsMain() && context_->Enter()) {
            auto context = std::exchange(context_, nullptr);
            auto promise = std::exchange(promise_, nullptr);
            promise->ResolvePromise(CefV8Value::CreateBool(data->GetBool(1)));
            context->Exit();
        }
        return true;
    }

    IMPLEMENT_REFCOUNTING(PageBindings);
};

class PermissionRenderer final : public CefApp, public CefRenderProcessHandler {
    // Cross-origin navigation can create the new browser before destroying the old one with the same ID.
    std::vector<std::pair<CefRefPtr<CefBrowser>, CefRefPtr<PageBindings>>> pages_;

    auto find(CefRefPtr<CefBrowser> browser) {
        return std::find_if(pages_.begin(), pages_.end(),
                            [&](const auto &entry) { return entry.first->IsSame(browser); });
    }

  public:
    CefRefPtr<CefRenderProcessHandler> GetRenderProcessHandler() override { return this; }

    void OnBrowserCreated(CefRefPtr<CefBrowser> browser, CefRefPtr<CefDictionaryValue> extra) override {
        if (extra && extra->GetBool("permissions") && !browser->IsPopup())
            pages_.emplace_back(browser, new PageBindings);
    }

    void OnBrowserDestroyed(CefRefPtr<CefBrowser> browser) override {
        if (auto it = find(browser); it != pages_.end())
            pages_.erase(it);
    }

    void OnFocusedNodeChanged(CefRefPtr<CefBrowser>, CefRefPtr<CefFrame> frame, CefRefPtr<CefDOMNode> node) override {
        if (!frame || !frame->IsMain())
            return;
        auto message = CefProcessMessage::Create("editor-bounds");
        if (node && node->IsElement() && node->IsEditable()) {
            const auto rect = node->GetElementBounds();
            auto args = message->GetArgumentList();
            args->SetInt(0, rect.x);
            args->SetInt(1, rect.y);
            args->SetInt(2, rect.height);
        }
        frame->SendProcessMessage(PID_BROWSER, message);
    }

    void OnContextCreated(CefRefPtr<CefBrowser> browser, CefRefPtr<CefFrame> frame,
                          CefRefPtr<CefV8Context> context) override {
        auto it = find(browser);
        if (it != pages_.end() && frame->IsMain() && context->IsSame(frame->GetV8Context()))
            it->second->install(context);
    }

    void OnContextReleased(CefRefPtr<CefBrowser> browser, CefRefPtr<CefFrame>,
                           CefRefPtr<CefV8Context> context) override {
        auto it = find(browser);
        if (it != pages_.end())
            it->second->release(context);
    }

    bool OnProcessMessageReceived(CefRefPtr<CefBrowser> browser, CefRefPtr<CefFrame> frame, CefProcessId source,
                                  CefRefPtr<CefProcessMessage> message) override {
        auto it = find(browser);
        return source == PID_BROWSER && it != pages_.end() && it->second->receive(frame, message);
    }

    IMPLEMENT_REFCOUNTING(PermissionRenderer);
};
