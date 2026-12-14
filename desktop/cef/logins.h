#pragma once

#include "include/cef_devtools_message_observer.h"
#include "login_script.h"
#include "navigation.h"

class Logins final : public CefDevToolsMessageObserver {
    using Dict = CefRefPtr<CefDictionaryValue>;
    static constexpr char world[] = "Canopy logins";
    static constexpr char binding[] = "canopyLoginEvent";
    bool enabled_ = false;
    int document_ = 0;
    int frame_request_ = 0;
    int world_request_ = 0;
    std::string frame_;
    std::string origin_;
    struct World {
        int id = 0;
        std::string frame, unique;
    };
    World world_;
    int context_ = 0;

    static Dict parse(const void *json, size_t length) {
        const auto value = CefParseJSON(json, length, JSON_PARSER_RFC);
        return value ? value->GetDictionary() : nullptr;
    }

    void call(CefRefPtr<CefBrowser> browser, const char *function, Dict input = nullptr) const {
        auto params = CefDictionaryValue::Create();
        params->SetString("uniqueContextId", world_.unique);
        params->SetString("functionDeclaration", function);
        params->SetBool("silent", true);
        if (input) {
            auto arg = CefDictionaryValue::Create();
            arg->SetDictionary("value", input);
            auto args = CefListValue::Create();
            args->SetDictionary(0, arg);
            params->SetList("arguments", args);
        }
        browser->GetHost()->ExecuteDevToolsMethod(0, "Runtime.callFunctionOn", params);
    }

  public:
    void reset() {
        document_ = frame_request_ = world_request_ = context_ = 0;
        frame_.clear();
        origin_.clear();
    }

    void attach(CefRefPtr<CefBrowser> browser) {
        auto host = browser->GetHost();
        auto params = CefDictionaryValue::Create();
        params->SetString("name", binding);
        params->SetString("executionContextName", world);
        host->ExecuteDevToolsMethod(0, "Runtime.enable", nullptr);
        host->ExecuteDevToolsMethod(0, "Runtime.addBinding", params);
    }

    void enable(CefRefPtr<CefBrowser> browser, int document, bool enabled) {
        enabled_ = enabled;
        if (!enabled && context_)
            call(browser, "function () { globalThis.canopyLoginsEnabled = false; }");
        inspect(browser, document);
    }

    void inspect(CefRefPtr<CefBrowser> browser, int document) {
        reset();
        if (!enabled_)
            return;
        document_ = document;
        if (document)
            frame_request_ = browser->GetHost()->ExecuteDevToolsMethod(0, "Page.getFrameTree", nullptr);
    }

    void OnDevToolsMethodResult(CefRefPtr<CefBrowser> browser, int id, bool ok, const void *data, size_t size) override {
        if (!ok || (id != frame_request_ && id != world_request_))
            return;
        auto reply = parse(data, size);
        if (!reply)
            return;
        if (id == frame_request_) {
            frame_request_ = 0;
            auto tree = reply->GetDictionary("frameTree");
            auto frame = tree ? tree->GetDictionary("frame") : nullptr;
            if (!frame || frame->HasKey("unreachableUrl"))
                return;
            frame_ = frame->GetString("id").ToString();
            origin_ = frame->GetString("securityOrigin").ToString();
            if (frame_.empty() || (!origin_.starts_with("https://") && !origin_.starts_with("http://")))
                return;
            auto params = CefDictionaryValue::Create();
            params->SetString("frameId", frame_);
            params->SetString("worldName", world);
            world_request_ = browser->GetHost()->ExecuteDevToolsMethod(0, "Page.createIsolatedWorld", params);
        } else {
            world_request_ = 0;
            if (world_.unique.empty() || world_.frame != frame_ || world_.id != reply->GetInt("executionContextId"))
                return;
            context_ = world_.id;
            call(browser, loginScript);
        }
    }

    void OnDevToolsAgentDetached(CefRefPtr<CefBrowser>) override {
        reset();
        world_ = {};
    }

    void OnDevToolsEvent(CefRefPtr<CefBrowser>, const CefString &method, const void *data, size_t size) override {
        if (method == "Runtime.executionContextsCleared") {
            context_ = 0;
            world_ = {};
        } else if (method == "Runtime.executionContextDestroyed") {
            auto params = parse(data, size);
            if (params && params->GetInt("executionContextId") == world_.id) {
                context_ = 0;
                world_ = {};
            }
        } else if (method == "Runtime.executionContextCreated") {
            auto params = parse(data, size);
            auto context = params ? params->GetDictionary("context") : nullptr;
            auto aux = context ? context->GetDictionary("auxData") : nullptr;
            if (!aux || aux->GetString("type") != "isolated" || context->GetString("name") != world)
                return;
            const auto frame = aux->GetString("frameId").ToString();
            if (frame.empty() || (!frame_.empty() && frame != frame_))
                return;
            context_ = 0;
            world_ = {context->GetInt("id"), frame, context->GetString("uniqueId").ToString()};
        } else if (method == "Runtime.bindingCalled" && context_ && !world_request_ && size < 512 * 1024) {
            auto params = parse(data, size);
            if (!params || params->GetString("name") != binding || params->GetInt("executionContextId") != context_)
                return;
            auto payload = params->GetString("payload").ToString();
            auto event = parse(payload.data(), payload.size());
            if (!event || event->GetString("origin") != origin_)
                return;
            auto kind = event->GetString("event");
            if (kind != "fields" && kind != "sent" && kind != "filled")
                return;
            event->SetInt("document", document_);
            SendEvent(event);
        }
    }

    void fill(CefRefPtr<CefBrowser> browser, int document, std::string_view input) const {
        if (document != document_ || !context_)
            return;
        auto login = parse(input.data(), input.size());
        if (!login || login->GetInt("document") != document_ || login->GetString("origin") != origin_)
            return;
        call(browser, R"js(function ({origin, username, password}) {
            if (window !== top || !isSecureContext || self.origin !== origin || location.origin !== origin) return;
            const fields = globalThis.__canopyLogins;
            const state = fields.state();
            const result = (!state.asks || state.password) && state.password === (typeof password === 'string')
                ? fields.fill(origin, username, password) : 'none';
            canopyLoginEvent(JSON.stringify({event: 'filled', origin, success: result === 'filled' || result === 'username'}));
        })js", login);
    }

    IMPLEMENT_REFCOUNTING(Logins);
};
