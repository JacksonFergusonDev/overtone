# Keep JNI-invoked MainActivity methods and native callbacks for the Android underlay.
-keepclassmembers class com.jacksonferguson.overtone.MainActivity {
    public void attachUnderlay();
    public void setUnderlayArea(float, float, float, float);
    public void setUnderlayVisible(boolean);
    public float getDisplayRefreshRate();
    public boolean isDisplayPowerSaving();
    public native void nativeOnSurfaceCreated(android.view.Surface);
    public native void nativeOnSurfaceChanged(int, int);
    public native void nativeOnSurfaceDestroyed();
}

# Keep what the page calls through `window.OvertoneAndroid`.
-keepclassmembers class com.jacksonferguson.overtone.** {
    @android.webkit.JavascriptInterface <methods>;
}
