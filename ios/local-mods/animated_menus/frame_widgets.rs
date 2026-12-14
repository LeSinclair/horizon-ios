// Animated Menus: the labelled widgets the frame has recorded so far (`hz_motion` moves them).

/// (label, rect, kind) of each widget recorded since the frame began.
pub fn current() -> Vec<(String, [f32; 4], super::Kind)> {
    super::WIDGETS.with_borrow(|(current, _, _)| {
        current
            .iter()
            .map(|w| (w.label.clone(), [w.x, w.y, w.w, w.h], w.kind))
            .collect()
    })
}
