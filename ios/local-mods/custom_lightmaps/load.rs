fn load(root: &Path, dimension: &str) {
    // Once per resource load: the overworld's environment is read first.
    if dimension == "overworld" {
        crate::gfx::hz_lightmap::load(root);
    }
}
