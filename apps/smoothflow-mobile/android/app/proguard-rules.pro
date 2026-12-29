-keepattributes *Annotation*, InnerClasses

# Tink finds its key managers by name.
-keep class com.google.crypto.tink.** { *; }
-dontwarn com.google.crypto.tink.**
