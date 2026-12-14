fn files(mut value: Vec<String>, root: &Path, feature: &str) -> Vec<String> {
    if feature == "ctm" {
        value.extend(crate::ctm::hz_athena::scan(root));
    }
    value
}
