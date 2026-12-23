#pragma once
#include "include/cef_input_event_utils.h"

#include <map>
#include <string>
#include <xkbcommon/xkbcommon.h>
#include <xkbcommon/xkbregistry.h>

// GPUI supplies the active XKB layout name and logical key, but no scan code.
// Invert the layout using Chromium's own XKB-to-USB table. Prefer the main
// keyboard over the keypad and the left modifier when both sides match.
class KeyCodes {
    std::string layout_;
    std::map<uint32_t, uint32_t> codes_;

    static xkb_keymap *Keymap(const std::string &name) {
        auto context = xkb_context_new(XKB_CONTEXT_NO_FLAGS);
        if (!context)
            return nullptr;
        xkb_keymap *map = nullptr;
        auto registry = rxkb_context_new(RXKB_CONTEXT_NO_FLAGS);
        if (registry && rxkb_context_parse_default_ruleset(registry)) {
            for (auto layout = rxkb_layout_first(registry); layout; layout = rxkb_layout_next(layout)) {
                auto description = rxkb_layout_get_description(layout);
                if (description && name == description) {
                    xkb_rule_names rules{};
                    rules.layout = rxkb_layout_get_name(layout);
                    rules.variant = rxkb_layout_get_variant(layout);
                    map = xkb_keymap_new_from_names(context, &rules, XKB_KEYMAP_COMPILE_NO_FLAGS);
                    break;
                }
            }
        }
        if (registry)
            rxkb_context_unref(registry);
        if (!map) {
            xkb_rule_names rules{};
            rules.layout = "us";
            map = xkb_keymap_new_from_names(context, &rules, XKB_KEYMAP_COMPILE_NO_FLAGS);
        }
        xkb_context_unref(context);
        return map;
    }

  public:
    void Layout(const std::string &name) {
        if (layout_ == name && !codes_.empty())
            return;
        layout_ = name;
        codes_.clear();
        auto map = Keymap(name);
        if (!map)
            return;
#define DOM_CODE_DECLARATION static constexpr std::pair<uint32_t, uint32_t> positions[] =
#define DOM_CODE(usb, evdev, xkb, win, mac, code, id) {xkb, usb}
#include "include/base/internal/cef_dom_code_data.inc"
#undef DOM_CODE
#undef DOM_CODE_DECLARATION
        for (unsigned level : {0, 1}) {
            for (auto [xkb, code] : positions) {
                if (!xkb || (code >= CEF_DOM_CODE_NUMPAD_DIVIDE && code <= CEF_DOM_CODE_NUMPAD_DECIMAL))
                    continue;
                const xkb_keysym_t *symbols;
                if (xkb_keymap_key_get_syms_by_level(map, xkb, 0, level, &symbols) != 1)
                    continue;
                auto key = CefNonPrintableDomKeyFromXKeysym(*symbols);
                if (!key) {
                    auto scalar = xkb_keysym_to_utf32(*symbols);
                    if (scalar < 32)
                        continue;
                    key = CEF_DOM_KEY_UNICODE_FLAG | scalar;
                }
                codes_.try_emplace(key, code);
            }
        }
        xkb_keymap_unref(map);
    }

    uint32_t Code(uint32_t key) {
        if (codes_.empty())
            Layout("");
        auto it = codes_.find(key);
        return it == codes_.end() ? CEF_DOM_CODE_NONE : it->second;
    }
};
