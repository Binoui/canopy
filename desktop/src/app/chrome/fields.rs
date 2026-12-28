use super::*;
use canopy::sync::Zeroizing;

pub(crate) fn edit(
    input: &mut Address,
    secret: Option<&mut Zeroizing<String>>,
    event: &KeyDownEvent,
    cx: &mut App,
) {
    let k = &event.keystroke;
    let key = k.key.as_str();
    let shift = k.modifiers.shift;
    let paste;
    let text = if k.modifiers.control || k.modifiers.platform {
        match key {
            "a" => {
                input.key("select-all", false);
                return;
            }
            "v" => {
                let Some(value) = cx.read_from_clipboard().and_then(|item| item.text()) else {
                    return;
                };
                paste = Zeroizing::new(value);
                paste.as_str()
            }
            "x" | "c" if secret.is_none() && !input.selection().is_empty() => {
                cx.write_to_clipboard(ClipboardItem::new_string(
                    input.text()[input.selection()].to_owned(),
                ));
                if key == "c" {
                    return;
                }
                ""
            }
            _ => return,
        }
    } else {
        match key {
            "backspace" | "delete" => {
                if input.selection().is_empty() {
                    input.key(if key == "backspace" { "left" } else { "right" }, true);
                }
                ""
            }
            "space" => " ",
            _ if input.key(key, shift) => return,
            _ => match &k.key_char {
                Some(s) => s.as_str(),
                None => return,
            },
        }
    };
    let Some(value) = secret else {
        return input.insert(text);
    };
    let selection = input.selection();
    let offset = |end| {
        value
            .char_indices()
            .nth(input.text()[..end].chars().count())
            .map_or(value.len(), |(i, _)| i)
    };
    let (start, end) = (offset(selection.start), offset(selection.end));
    let mut next = Zeroizing::new(String::with_capacity(value.len() + text.len()));
    next.push_str(&value[..start]);
    next.extend(
        text.chars()
            .filter(|c| !c.is_control() && !matches!(c, '\u{2028}' | '\u{2029}')),
    );
    input.insert(&"•".repeat(next[start..].chars().count()));
    next.push_str(&value[end..]);
    *value = next;
}

pub(crate) fn editor(address: &Address, hint: &'static str, cx: &App) -> Div {
    let c = colors(cx);
    let value = address.text();
    let selection = address.selection();
    row()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .child(
            row().min_w_0().overflow_hidden().justify_end().child(
                div()
                    .flex_shrink_0()
                    .child(value[..selection.start].to_owned()),
            ),
        )
        .child(
            div()
                .flex_shrink_0()
                .bg(rgb(c.selection))
                .when(selection.is_empty(), |s| {
                    s.w(px(2.)).h(px(19.)).rounded(px(1.)).bg(rgb(c.green))
                })
                .child(value[selection.clone()].to_owned()),
        )
        .when(!hint.is_empty() && value.is_empty(), |s| {
            s.child(label(hint).text_color(rgb(c.muted)))
        })
        .child(
            div()
                .flex_shrink_0()
                .child(value[selection.end..].to_owned()),
        )
}
