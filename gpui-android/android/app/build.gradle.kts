plugins {
    id("com.android.application")
}

android {
    compileSdk = 37
    namespace = "com.openrustbooks.gpui"

    defaultConfig {
        applicationId = "com.openrustbooks.gpui"
        minSdk = 26
        targetSdk = 37
        versionCode = 1
        versionName = "0.1.0"
    }
}
