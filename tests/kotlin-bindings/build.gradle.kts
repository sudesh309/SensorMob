plugins { kotlin("jvm") version "2.4.10" }

dependencies {
    implementation("net.java.dev.jna:jna:5.19.1")
    testImplementation(kotlin("test"))
}

val root = projectDir.resolve("../..")
sourceSets.main { kotlin.srcDir(layout.buildDirectory.dir("uniffi")) }
kotlin { jvmToolchain(21) }

tasks.test {
    useJUnitPlatform()
    systemProperty("jna.library.path", root.resolve("target/debug").path)
    systemProperty("daemon", root.resolve("target/debug/sensbridge-pi").path)
    outputs.upToDateWhen { false } // the library is not a declared input
    testLogging { events("passed", "failed", "skipped"); exceptionFormat = org.gradle.api.tasks.testing.logging.TestExceptionFormat.FULL }
}
