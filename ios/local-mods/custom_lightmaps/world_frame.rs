fn world_frame(frame: &Frame) {
    let world = if frame.nether_lighting {
        -1
    } else if frame.end_sky {
        1
    } else {
        0
    };
    hz_lightmap::frame(
        world,
        frame.pack.rain,
        frame.pack.thunder,
        !frame.lightning.bolts.is_empty(),
        frame.pack.day_time,
    );
}
