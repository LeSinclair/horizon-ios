fn world_sync_open(
    game: &mut crate::game::Game<'_>,
    folder: &str,
    create: Option<&horizon_client::title::WorldOptions>,
) -> std::ops::ControlFlow<Result<()>> {
    use horizon_client::hz_world_sync::{OpenError, open};
    if create.is_some() {
        return std::ops::ControlFlow::Continue(()); // a brand-new world: nothing to sync yet
    }
    let message = match open(folder) {
        Ok(()) => return std::ops::ControlFlow::Continue(()),
        Err(OpenError::Message(m)) => m,
        Err(OpenError::Login(url, m)) => {
            packs::open_uri(&url);
            m
        }
    };
    log::warn!("{message}");
    if let Some(title) = game.title.as_mut() {
        let back = std::mem::replace(&mut title.mode, horizon_client::title::Mode::Main);
        title.mode = horizon_client::title::Mode::Error { message, return_to: Box::new(back), alert: None };
    }
    std::ops::ControlFlow::Break(Ok(()))
}
