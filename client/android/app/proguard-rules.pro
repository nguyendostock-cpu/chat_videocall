# R8 / ProGuard rules for Chat & Video Call Android Release (US-031)
-keepattributes *Annotation*,Signature,InnerClasses,EnclosingMethod

# Keep Flutter engine, FRB JNI & custom platform channels
-keep class io.flutter.app.** { *; }
-keep class io.flutter.plugin.** { *; }
-keep class io.flutter.util.** { *; }
-keep class io.flutter.view.** { *; }
-keep class io.flutter.embedding.** { *; }
-keep class com.chatvideocall.client.** { *; }
-keepclassmembers class com.chatvideocall.client.** {
    <init>(...);
    @android.webkit.JavascriptInterface <methods>;
}

# Keep WebRTC native JNI bindings
-keep class org.webrtc.** { *; }
-dontwarn org.webrtc.**

# Keep Firebase Cloud Messaging service entrypoints
-keep class com.google.firebase.messaging.** { *; }
-dontwarn com.google.firebase.messaging.**

# Suppress missing optional Flutter Play Store deferred-component classes
-dontwarn com.google.android.play.core.**

# Strip verbose debug logs in release
-assumenosideeffects class android.util.Log {
    public static boolean isLoggable(java.lang.String, int);
    public static int v(...);
    public static int d(...);
}
