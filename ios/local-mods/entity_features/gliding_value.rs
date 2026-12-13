fn gliding_value(animation: &Animation, m: &Mob) {
    // The shared variables are read once per mob per frame, right after this.
    if animation.globals.is_empty() {
        return;
    }
    let i = global("global_var.hz_is_gliding");
    if animation.globals.iter().any(|&(_, g)| g == i) {
        lock(&GLOBALS).values[i as usize] = flag(m.extra.fall_flying);
    }
}
