fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    out.extend(crate::hud::hz_guis::files(dir));
}
