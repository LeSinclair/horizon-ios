fn any() -> std::ops::ControlFlow<bool> {
    if crate::emissive::etf_skins::any() {
        std::ops::ControlFlow::Break(false)
    } else {
        std::ops::ControlFlow::Continue(())
    }
}
