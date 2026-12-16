fn world_sync_region(root: &std::path::Path, folder: &str, rx: i32, rz: i32) {
    crate::hz_world_sync::region(&root.join(format!("{folder}/r.{rx}.{rz}.mca")));
}
