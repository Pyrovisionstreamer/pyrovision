-dontobfuscate

-keep class ca.pyrovision.tv.core.binding.input.evdev.* {*;}

-keep class ca.pyrovision.tv.core.nvstream.jni.* {*;}

-keep class sun.misc.Unsafe {*;}
-dontwarn java.nio.file.*
-dontwarn org.codehaus.mojo.animal_sniffer.IgnoreJRERequirement
-dontwarn okio.**

-keep class org.bouncycastle.jcajce.provider.asymmetric.* {*;}
-keep class org.bouncycastle.jcajce.provider.asymmetric.util.* {*;}
-keep class org.bouncycastle.jcajce.provider.asymmetric.rsa.* {*;}
-keep class org.bouncycastle.jcajce.provider.digest.** {*;}
-keep class org.bouncycastle.jcajce.provider.symmetric.** {*;}
-keep class org.bouncycastle.jcajce.spec.* {*;}
-keep class org.bouncycastle.jce.** {*;}
-dontwarn javax.naming.**

-dontwarn javax.jmdns.impl.DNSCache
-dontwarn org.slf4j.**

-keep class ca.pyrovision.tv.pyrowave.PyroWaveNative {*;}
