// :app is SmoothFlow, the phone app for the agents on your Mac. What needs no phone (frames,
// the board's rules, the crypto) is plain Kotlin, so `:app:testDebugUnitTest` covers it on a JVM.
import org.jetbrains.kotlin.gradle.dsl.JvmTarget

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.android)
    alias(libs.plugins.kotlin.compose)
    alias(libs.plugins.kotlin.serialization)
}

kotlin {
    compilerOptions {
        jvmTarget.set(JvmTarget.JVM_17)
    }
}

android {
    lint {
        // This check of androidx.lifecycle crashes with this Kotlin. It is about LiveData, which the app doesn't use.
        disable += "NullSafeMutableLiveData"
    }

    namespace = "ai.smoo.smoothflow.app"
    compileSdk = 35

    defaultConfig {
        applicationId = "ai.smoo.smoothflow"
        minSdk = 26
        targetSdk = 35
        versionCode = (project.findProperty("smoothflow.versionCode") as String?)?.toInt() ?: 1
        versionName = (project.findProperty("smoothflow.versionName") as String?) ?: "0.1.0"
        vectorDrawables { useSupportLibrary = true }
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"

        // The mock Mac on this computer, as the emulator sees it.
        buildConfigField("String", "MOCK_URL", "\"${project.findProperty("smoothflow.mockUrl") ?: "ws://10.0.2.2:8787/ws"}\"")
    }

    buildTypes {
        // Unsigned here: whoever releases it signs it.
        release {
            isMinifyEnabled = false
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }

    packaging {
        resources.excludes += setOf("META-INF/AL2.0", "META-INF/LGPL2.1", "META-INF/INDEX.LIST")
    }

    // libsmoothflow_vt.so (libghostty-vt and its JNI bridge), built by scripts/build-ghostty-vt.sh
    // into the gitignored ../.ghostty-vt. Without it the terminal shows plain-text snapshots, so a
    // plain `./gradlew` still builds.
    sourceSets["main"].jniLibs.srcDir(rootProject.file(".ghostty-vt/jniLibs"))

    // A picture from the Guard's own encoder, for the decoder's test.
    sourceSets["androidTest"].assets.srcDir(rootProject.file("../mock/board"))
}

// The terminal font: the same files the iPhone app has (ios/App/Fonts, OFL), copied in at build time.
abstract class CopyTerminalFonts : DefaultTask() {
    @get:InputDirectory
    abstract val source: DirectoryProperty

    @get:OutputDirectory
    abstract val output: DirectoryProperty

    @TaskAction
    fun copy() {
        val out = output.get().asFile.resolve("fonts")
        out.deleteRecursively()
        out.mkdirs()
        source.get().asFile.listFiles { f -> f.name.startsWith("JetBrainsMonoNerdFont-") && f.name.endsWith(".ttf") || f.name.endsWith("-OFL.txt") }
            ?.forEach { it.copyTo(out.resolve(it.name), overwrite = true) }
    }
}

val copyTerminalFonts = tasks.register<CopyTerminalFonts>("copyTerminalFonts") {
    source.set(rootProject.layout.projectDirectory.dir("../ios/App/Fonts"))
}

androidComponents {
    onVariants { variant ->
        variant.sources.assets?.addGeneratedSourceDirectory(copyTerminalFonts, CopyTerminalFonts::output)
    }
}

dependencies {
    implementation(libs.kotlinx.coroutines.android)
    implementation(libs.kotlinx.serialization.json)
    implementation(libs.okhttp)

    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.activity.compose)
    implementation(libs.androidx.lifecycle.runtime.compose)

    implementation(platform(libs.androidx.compose.bom))
    implementation(libs.androidx.compose.ui)
    implementation(libs.androidx.compose.ui.tooling.preview)
    implementation(libs.androidx.compose.material3)
    implementation(libs.androidx.compose.material.icons)

    implementation(libs.androidx.datastore.preferences)
    implementation(libs.google.tink.android)
    implementation(libs.google.code.scanner)

    testImplementation(libs.junit)
    testImplementation(libs.kotlinx.coroutines.test)

    // UI tests on an emulator, against the mock Mac (../mock/server.mjs) on this computer.
    androidTestImplementation(platform(libs.androidx.compose.bom))
    androidTestImplementation(libs.androidx.compose.ui.test.junit4)
    androidTestImplementation(libs.androidx.test.runner)
    androidTestImplementation(libs.androidx.test.core.ktx)
    androidTestImplementation(libs.androidx.test.ext.junit)
    androidTestImplementation(libs.kotlinx.coroutines.test)
    debugImplementation(libs.androidx.compose.ui.test.manifest)
}
