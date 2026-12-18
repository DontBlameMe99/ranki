#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_ranki_android_RankiLifecycle_nativeForeground(
    _env: *mut std::ffi::c_void,
    _lifecycle: *mut std::ffi::c_void,
) {
    ranki_ui::foreground();
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_ranki_android_RankiLifecycle_nativeKeepsScreenAwake(
    _env: *mut std::ffi::c_void,
    _lifecycle: *mut std::ffi::c_void,
) -> u8 {
    u8::from(ranki_ui::keep_screen_awake())
}
