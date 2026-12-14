fn slope(pad: &Padded, pos: [i32; 3], face: D) {
    super::hz_natural::slope(&pad.blocks, pos, face as usize);
}
