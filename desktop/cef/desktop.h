#pragma once

#include "desktop_script.h"
#include "navigation.h"

class Desktop {
    // Leave room under SendEvent's 1 MiB limit even with JSON escaping.
    static constexpr size_t max_copy_length = 128 * 1024;
    CefRefPtr<CefV8Context> context_;
    CefRefPtr<CefV8Value> callback_;
    int serial_ = 0;

  public:
    void install(CefRefPtr<CefV8Context> context, CefRefPtr<CefV8Handler> handler) {
        CefRefPtr<CefV8Value> install;
        CefRefPtr<CefV8Exception> error;
        if (!context->Eval(desktopScript, {}, 1, install, error) || !install->IsFunction())
            return;
        auto fn = install->ExecuteFunction(nullptr, {CefV8Value::CreateFunction("ask", handler),
                                                     CefV8Value::CreateFunction("desktop", handler)});
        if (fn && fn->IsFunction()) {
            context_ = context;
            callback_ = fn;
        }
    }

    void release(CefRefPtr<CefV8Context> context) {
        if (context_ && context->IsSame(context_)) {
            context_ = nullptr;
            callback_ = nullptr;
        }
    }

    bool send(const CefV8ValueList &args, CefRefPtr<CefV8Value> &result) {
        auto context = CefV8Context::GetCurrentContext();
        if (!context_ || !context_->IsSame(context) || args.size() < 2)
            return true;
        const auto action = args[1]->GetStringValue();
        const bool stop = action == "close" || action == "clear";
        const int id = stop && args.size() == 3 ? args[2]->GetIntValue() : ++serial_;
        auto message = CefProcessMessage::Create("desktop");
        auto data = message->GetArgumentList();
        data->SetInt(0, id);
        data->SetString(1, args[0]->GetStringValue());
        data->SetString(2, action);
        if (action == "copy") {
            if (args.size() != 3 || !args[2]->IsString())
                return true;
            auto text = args[2]->GetStringValue();
            if (text.empty() || text.length() > max_copy_length)
                return true;
            data->SetString(3, text);
        }
        if (action == "locate" && args.size() == 3)
            data->SetBool(3, args[2]->GetBoolValue());
        if (action == "notify" && args.size() == 5) {
            for (int i = 2; i < 5; ++i)
                data->SetString(i + 1, args[i]->GetStringValue());
        }
        context->GetFrame()->SendProcessMessage(PID_BROWSER, message);
        result = CefV8Value::CreateInt(id);
        return true;
    }

    static void request(int document, const std::string &site, CefRefPtr<CefListValue> data) {
        if (!document || site.empty() || data->GetString(1) != site || data->GetInt(0) <= 0)
            return;
        const auto action = data->GetString(2);
        auto event = CefDictionaryValue::Create();
        event->SetInt("document", document);
        event->SetString("origin", site);
        if (action == "copy") {
            if (data->GetSize() != 4)
                return;
            auto text = data->GetString(3);
            if (text.empty() || text.length() > max_copy_length)
                return;
            event->SetString("event", "pagecopy");
            event->SetString("text", text);
            return SendEvent(event);
        }
        if (action == "notify") {
            if (data->GetSize() != 6 || data->GetString(3).length() > 512 ||
                data->GetString(4).length() > 4096 || data->GetString(5).length() > 256)
                return;
            event->SetString("title", data->GetString(3));
            event->SetString("body", data->GetString(4));
            event->SetString("tag", data->GetString(5));
        } else if (action == "locate") {
            event->SetBool("precise", data->GetBool(3));
        } else if (action != "close" && action != "clear") {
            return;
        }
        event->SetString("event", "desktop");
        event->SetInt("id", data->GetInt(0));
        event->SetString("action", action);
        SendEvent(event);
    }

    static void reply(CefRefPtr<CefBrowser> browser, int document, const std::string &site,
                      std::string_view input) {
        const auto key = std::to_string(document) + " " + site + " ";
        if (!document || site.empty() || !input.starts_with(key))
            return;
        input.remove_prefix(key.size());
        int id;
        const auto end = input.data() + input.size();
        auto [space, ec] = std::from_chars(input.data(), end, id);
        if (ec != std::errc{} || space == end || *space != ' ' || id <= 0)
            return;
        auto message = CefProcessMessage::Create("desktop");
        message->GetArgumentList()->SetInt(0, id);
        message->GetArgumentList()->SetString(1, std::string(space + 1, end));
        browser->GetMainFrame()->SendProcessMessage(PID_RENDERER, message);
    }

    bool receive(CefRefPtr<CefFrame> frame, CefRefPtr<CefListValue> data) {
        auto context = context_;
        if (context && frame->IsMain() && frame->GetIdentifier() == context->GetFrame()->GetIdentifier() &&
            context->Enter()) {
            if (!data->GetSize())
                callback_->ExecuteFunction(nullptr, {});
            else
                callback_->ExecuteFunction(nullptr, {CefV8Value::CreateInt(data->GetInt(0)),
                                                      CefV8Value::CreateString(data->GetString(1))});
            context->Exit();
        }
        return true;
    }
};
