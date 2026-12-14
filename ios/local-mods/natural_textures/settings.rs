fn settings(root: &Path, draws: bool) {
    if draws {
        crate::mesher::hz_natural::load(root);
    }
}
