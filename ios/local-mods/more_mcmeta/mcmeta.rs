fn mcmeta(path: &Path) -> std::ops::ControlFlow<io::Result<String>> {
    match hz_moremcmeta_meta::standing_in(path) {
        Some(text) => std::ops::ControlFlow::Break(Ok(text)),
        None => std::ops::ControlFlow::Continue(()),
    }
}
