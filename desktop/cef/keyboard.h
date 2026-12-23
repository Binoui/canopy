#pragma once
#include "key_codes.h"
#include "navigation.h"

#include <algorithm>
#include <charconv>
#include <map>

class Keyboard {
    KeyCodes codes_;
    std::map<std::string, CefKeyboardInputEvent> pressed_;
    bool composing_ = false;
    std::string selection_, frame_;
    unsigned revision_ = 0;

    static uint32_t Named(std::string_view key) {
        static constexpr std::pair<std::string_view, uint32_t> names[] = {
            {"enter", CEF_DOM_KEY_ENTER}, {"backspace", CEF_DOM_KEY_BACKSPACE}, {"tab", CEF_DOM_KEY_TAB},
            {"escape", CEF_DOM_KEY_ESCAPE}, {"left", CEF_DOM_KEY_ARROW_LEFT}, {"right", CEF_DOM_KEY_ARROW_RIGHT},
            {"up", CEF_DOM_KEY_ARROW_UP}, {"down", CEF_DOM_KEY_ARROW_DOWN}, {"delete", CEF_DOM_KEY_DEL},
            {"insert", CEF_DOM_KEY_INSERT}, {"home", CEF_DOM_KEY_HOME}, {"end", CEF_DOM_KEY_END},
            {"pageup", CEF_DOM_KEY_PAGE_UP}, {"pagedown", CEF_DOM_KEY_PAGE_DOWN},
            {"shift", CEF_DOM_KEY_SHIFT}, {"control", CEF_DOM_KEY_CONTROL}, {"alt", CEF_DOM_KEY_ALT},
            {"meta", CEF_DOM_KEY_META}, {"space", CEF_DOM_KEY_UNICODE_FLAG | ' '},
        };
        for (auto [name, value] : names)
            if (key == name)
                return value;
        if (key.starts_with("f")) {
            int number;
            auto end = key.data() + key.size();
            auto [next, error] = std::from_chars(key.data() + 1, end, number);
            if (error == std::errc{} && next == end && number >= 1 && number <= 24)
                return CEF_DOM_KEY_F1 + number - 1;
        }
        return CEF_DOM_KEY_UNIDENTIFIED;
    }

    static void Text(CefBrowserHost &host, const std::u16string &text, unsigned flags) {
        for (size_t i = 0; i < text.size(); ++i) {
            CefKeyboardInputEvent event;
            event.type = CEF_KEY_EVENT_CHAR;
            event.modifiers = flags;
            event.windows_key_code = event.text[0] = event.unmodified_text[0] = text[i];
            uint32_t scalar = text[i];
            if (scalar >= 0xd800 && scalar <= 0xdbff && i + 1 < text.size()) {
                event.text[1] = event.unmodified_text[1] = text[++i];
                scalar = 0x10000 + ((scalar - 0xd800) << 10) + (text[i] - 0xdc00);
            }
            event.dom_key = CEF_DOM_KEY_UNICODE_FLAG | scalar;
            host.SendKeyboardEvent(event);
        }
    }

  public:
    void Key(CefBrowserHost &host, const std::string &key, bool down, unsigned flags, uint32_t scalar) {
        auto dom_key = scalar ? CEF_DOM_KEY_UNICODE_FLAG | scalar : Named(key);
        auto code = codes_.Code(dom_key);
        // Releasing Shift first can change the character between down and up.
        auto held = pressed_.find(key);
        if (held == pressed_.end() && code) {
            held = std::find_if(pressed_.begin(), pressed_.end(),
                                [code](const auto &entry) { return entry.second.dom_code == code; });
        }
        if (!down) {
            if (held == pressed_.end())
                return;
            auto pressed = pressed_.extract(held);
            auto &event = pressed.mapped();
            event.type = CEF_KEY_EVENT_KEYUP;
            if (scalar)
                event.dom_key = dom_key;
            event.modifiers = flags;
            return host.SendKeyboardEvent(event);
        }
        const bool first = held == pressed_.end();
        auto &event = first ? pressed_[key] : held->second;
        event.type = CEF_KEY_EVENT_RAWKEYDOWN;
        event.modifiers = flags | (first ? 0 : CEF_EVENTFLAG_IS_REPEAT);
        event.dom_key = dom_key;
        event.dom_code = code;
        event.windows_key_code = CefWindowsKeyCodeFromDomCodeAndKey(event.dom_code, event.dom_key);
        host.SendKeyboardEvent(event);
        if (key == "enter")
            Text(host, u"\r", event.modifiers);
    }

    void SiteKey(CefBrowserHost &host, const std::string &key) {
        uint32_t scalar = 0;
        std::from_chars(key.data(), key.data() + key.size(), scalar);
        Key(host, key, true, 0, scalar);
        if (scalar >= 32 && scalar <= 0xffff)
            Text(host, {char16_t(scalar)}, 0);
        else if (scalar > 0xffff && scalar <= 0x10ffff) {
            scalar -= 0x10000;
            Text(host, {char16_t(0xd800 + (scalar >> 10)), char16_t(0xdc00 + (scalar & 1023))}, 0);
        }
        Key(host, key, false, 0, 0);
    }

    void Blur(CefBrowserHost &host) {
        if (std::exchange(composing_, false))
            host.ImeCancelComposition();
        for (auto &[key, event] : std::exchange(pressed_, {})) {
            event.type = CEF_KEY_EVENT_KEYUP;
            event.modifiers = 0;
            host.SendKeyboardEvent(event);
        }
    }

    void Selection(CefRefPtr<CefFrame> frame, const CefString &text) {
        revision_ = (revision_ + 1) & INT_MAX;
        frame_ = frame ? frame->GetIdentifier().ToString() : "";
        selection_ = text.ToString();
    }

    void Edit(CefBrowser &browser, int document, const std::string &operation) {
        auto host = browser.GetHost();
        if (operation.starts_with("layout ")) {
            auto name = CefParseJSON(operation.substr(7), JSON_PARSER_RFC);
            if (name && name->GetType() == VTYPE_STRING)
                codes_.Layout(name->GetString());
            return;
        }
        if (operation == "blur")
            return Blur(*host);
        int offset = 0;
        unsigned flags, scalar, start, end;
        if ((operation.starts_with("down ") || operation.starts_with("up ")) &&
            sscanf(operation.c_str(), "%*s %u %u %n", &flags, &scalar, &offset) == 2 && offset > 0) {
            return Key(*host, operation.substr(offset), operation.starts_with("down "), flags, scalar);
        }
        if (operation == "cancel" || operation == "finish") {
            if (std::exchange(composing_, false)) {
                if (operation == "cancel")
                    host->ImeCancelComposition();
                else
                    host->ImeFinishComposingText(false);
            }
            return;
        }
        if (sscanf(operation.c_str(), "mark %u %u %n", &start, &end, &offset) == 2 && offset > 0) {
            auto text = CefParseJSON(operation.substr(offset), JSON_PARSER_RFC);
            if (text && text->GetType() == VTYPE_STRING && start <= end && end <= text->GetString().length()) {
                composing_ = true;
                host->ImeSetComposition(text->GetString(), {}, CefRange::InvalidRange(), {start, end});
            }
            return;
        }
        if (sscanf(operation.c_str(), "text %u %n", &flags, &offset) == 1 && offset > 0) {
            auto text = CefParseJSON(operation.substr(offset), JSON_PARSER_RFC);
            if (!text || text->GetType() != VTYPE_STRING)
                return;
            if (std::exchange(composing_, false))
                host->ImeCommitText(text->GetString(), CefRange::InvalidRange(), 0);
            else
                Text(*host, text->GetString().ToString16(), flags);
            return;
        }
        auto frame = browser.GetFocusedFrame();
        if (!frame)
            return;
        int request;
        unsigned revision;
        const bool selected = !selection_.empty() && frame->GetIdentifier() == frame_;
        if (sscanf(operation.c_str(), "copy %d", &request) == 1) {
            auto event = CefDictionaryValue::Create();
            event->SetString("event", "clipboard");
            event->SetInt("document", document);
            event->SetInt("request", request);
            event->SetInt("revision", revision_);
            event->SetString("text", selected ? selection_ : "");
            SendEvent(event);
        } else if (sscanf(operation.c_str(), "cut %u", &revision) == 1 && selected && revision == revision_) {
            frame->Cut();
        } else if (operation == "select")
            frame->SelectAll();
        else if (operation == "undo")
            frame->Undo();
        else if (operation == "redo")
            frame->Redo();
        else if (operation.starts_with("paste ")) {
            auto text = CefParseJSON(operation.substr(6), JSON_PARSER_RFC);
            if (text && text->GetType() == VTYPE_STRING) {
                auto params = CefDictionaryValue::Create();
                params->SetString("text", text->GetString());
                host->ExecuteDevToolsMethod(0, "Input.insertText", params);
            }
        }
    }
};
