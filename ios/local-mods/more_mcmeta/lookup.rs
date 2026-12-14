fn lookup(emissive: &Emissive) -> std::ops::ControlFlow<Option<&str>> {
    match hz_moremcmeta_overlays::recalled(&emissive.overlays) {
        Some(overlay) => std::ops::ControlFlow::Break(Some(overlay)),
        None => std::ops::ControlFlow::Continue(()),
    }
}
