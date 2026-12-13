fn blink(value: Option<&Blink>) -> Option<&Blink> {
    let noted = crate::emissive::etf_skins::take_blink();
    value.or(noted)
}
