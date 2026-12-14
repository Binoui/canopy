use super::{BAR, Probe, RAIL};
use gpui::{
    Context, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput, ScrollDelta,
    ScrollEvent, Window, point, px,
};
use std::time::{Duration, Instant};

// Only the moving sky in the fixture has a broad band of warm peach pixels.
// A video clock also advances when a broken decoder shows solid green.
fn sky(probe: &Probe) -> Option<u32> {
    let frame = probe.frame.as_ref()?;
    let (width, height) = frame.size;
    let bytes = frame.image.as_bytes(0)?;
    let mut warm = 0;
    for row in bytes
        .chunks_exact(width as usize * 4)
        .take(height as usize * 3 / 4)
        .step_by(8)
    {
        for &[blue, green, red, _] in row.as_chunks::<4>().0.iter().step_by(8) {
            if red > 185 && green > 80 && blue < 180 && red.saturating_sub(green) > 24 {
                warm += 1;
            }
        }
    }
    (warm > 24).then_some(warm)
}

pub fn drive(window: &Window, cx: &Context<Probe>) {
    cx.spawn_in(window, async move |this, cx| {
        let mut start = Instant::now();
        let mut step = 0;
        let mut first_frame = true;
        let mut previous = None;
        let mut changed = false;
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            let Ok((frames, menu, sample)) = this.read_with(cx, |probe, _| {
                (
                    probe.presented,
                    probe.menu,
                    if step < 3 && !changed {
                        sky(probe)
                    } else {
                        None
                    },
                )
            }) else {
                return;
            };
            if first_frame && frames > 0 {
                start = Instant::now();
                first_frame = false;
            }
            if let Some(value) = sample
                && previous.replace(value).is_some_and(|old| old != value)
            {
                changed = true;
                eprintln!("Sky colors changed");
            }
            let timeout = start.elapsed() > Duration::from_secs(12);
            if timeout && step < 5 {
                eprintln!("Smoke timed out. Keep the GPUI window visible so the compositor schedules redraws.");
            }
            if timeout || step == 5 {
                eprintln!("Smoke finished after {frames} scene updates, step {step}");
                let _ = cx.update(|window, _| window.remove_window());
                return;
            }
            if frames < [20, 35, 44, 104, 124][step] {
                continue;
            }
            let _ = cx.update(|window, cx| {
                let width = f32::from(window.viewport_size().width);
                let pos = match step {
                    0 | 1 => point(px(width - 54.), px(BAR / 2.)),
                    2 => point(px(width - (width - RAIL) * 0.06 - 40.), px(BAR + 30.)),
                    _ => point(px(RAIL + 140.), px(BAR + 160.)),
                };
                window.dispatch_event(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position: pos,
                        ..Default::default()
                    }),
                    cx,
                );
                if step < 3 {
                    if (step == 1) != menu {
                        eprintln!("Unexpected overlay state");
                        return;
                    }
                    window.dispatch_event(
                        PlatformInput::MouseDown(MouseDownEvent {
                            position: pos,
                            button: MouseButton::Left,
                            click_count: 1,
                            ..Default::default()
                        }),
                        cx,
                    );
                    window.dispatch_event(
                        PlatformInput::MouseUp(MouseUpEvent {
                            position: pos,
                            button: MouseButton::Left,
                            click_count: 1,
                            ..Default::default()
                        }),
                        cx,
                    );
                } else {
                    if step == 4 {
                        eprintln!("Smoke scrolling up");
                    }
                    window.dispatch_event(
                        PlatformInput::Scroll(ScrollEvent {
                            position: pos,
                            delta: ScrollDelta::Pixels(point(
                                px(0.),
                                px(if step == 3 { -140. } else { 140. }),
                            )),
                            ..Default::default()
                        }),
                        cx,
                    );
                }
                step += 1;
            });
        }
    })
    .detach();
}
