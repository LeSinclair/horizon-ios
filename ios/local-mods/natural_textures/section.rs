fn section(mesher: &Mesher<'_>, region: &[[Option<&Chunk>; 3]; 3], sy: i32) {
    if let Some(center) = region[1][1] {
        let origin = [center.x * 16, center.min_y() + sy * 16, center.z * 16];
        crate::mesher::hz_natural::section(mesher.render, origin);
    }
}
