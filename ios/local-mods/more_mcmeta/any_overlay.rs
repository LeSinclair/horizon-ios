fn any_overlay() -> std::ops::ControlFlow<bool> {
    if hz_moremcmeta_overlays::any() {
        std::ops::ControlFlow::Break(false)
    } else {
        std::ops::ControlFlow::Continue(())
    }
}
