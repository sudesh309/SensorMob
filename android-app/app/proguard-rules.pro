# JNA finds classes and fields by name; UniFFI's generated code relies on it.
-keep class com.sun.jna.** { *; }
-keep class org.sensbridge.core.** { *; }
-dontwarn java.awt.**
