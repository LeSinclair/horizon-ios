fn gliding_name(layout: &mut Layout<'_, '_>, name: &str) -> std::ops::ControlFlow<Option<u32>> {
    // EMF's `is_gliding` (elytra flight): a shared variable the draw sets per mob first.
    if name == "is_gliding" {
        let slot = named(&mut layout.globals, &mut layout.next, "global_var.hz_is_gliding");
        return std::ops::ControlFlow::Break(Some(slot));
    }
    std::ops::ControlFlow::Continue(())
}
