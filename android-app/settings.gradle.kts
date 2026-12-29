pluginManagement {
    // Google's copy of Maven Central. The original often refuses GitHub's shared
    // machines with "Too Many Requests"; it stays as a fallback for missing files.
    val centralCopy = "https://maven-central.storage-download.googleapis.com/maven2/"
    repositories { google(); maven(centralCopy); mavenCentral(); gradlePluginPortal() }
}
dependencyResolutionManagement {
    repositoriesMode = RepositoriesMode.FAIL_ON_PROJECT_REPOS
    val centralCopy = "https://maven-central.storage-download.googleapis.com/maven2/" // as above
    repositories { google(); maven(centralCopy); mavenCentral() }
}
rootProject.name = "SensBridge"
include(":app")
