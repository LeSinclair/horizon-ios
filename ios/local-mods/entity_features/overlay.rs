fn overlay(value: Option<&str>) -> Option<&str> {
    let noted = etf_skins::take_overlay();
    value.or(noted)
}
