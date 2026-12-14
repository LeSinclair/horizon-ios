fn athena_off() {
    // Not gated on Horizon iOS (it skips a helper naming native_gate("athena")): every load starts
    // with Athena off, and `athena_on` (gated) turns it on.
    horizon_optifine::ctm::hz_athena::switch(false);
}
