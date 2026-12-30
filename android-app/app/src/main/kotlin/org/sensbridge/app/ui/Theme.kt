package org.sensbridge.app.ui

import android.content.Context
import android.content.ContextWrapper
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.enableEdgeToEdge
import androidx.annotation.DrawableRes
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import org.sensbridge.app.Appearance
import org.sensbridge.app.R

// Made with Google's Material color utilities from the blue of the app's icon. All roles
// are set: Material fills in purple for the ones that are missing.
internal val lightScheme = lightColorScheme(
    primary = Color(0xFF1B5EAC), onPrimary = Color(0xFFFFFFFF), primaryContainer = Color(0xFFD5E3FF), onPrimaryContainer = Color(0xFF004689),
    inversePrimary = Color(0xFFA8C8FF), secondary = Color(0xFF555F71), onSecondary = Color(0xFFFFFFFF), secondaryContainer = Color(0xFFD9E3F8),
    onSecondaryContainer = Color(0xFF3D4758), tertiary = Color(0xFF006A64), onTertiary = Color(0xFFFFFFFF), tertiaryContainer = Color(0xFF9DF2E9),
    onTertiaryContainer = Color(0xFF00504B), background = Color(0xFFF9F9FE), onBackground = Color(0xFF1A1C1F), surface = Color(0xFFF9F9FE),
    onSurface = Color(0xFF1A1C1F), surfaceVariant = Color(0xFFE0E2EC), onSurfaceVariant = Color(0xFF43474E), surfaceTint = Color(0xFF1B5EAC),
    inverseSurface = Color(0xFF2F3034), inverseOnSurface = Color(0xFFF1F0F5), error = Color(0xFFBA1A1A), onError = Color(0xFFFFFFFF),
    errorContainer = Color(0xFFFFDAD6), onErrorContainer = Color(0xFF93000A), outline = Color(0xFF6F727A), outlineVariant = Color(0xFFC4C6CF), // outline: a little darker than generated, 4.8 instead of 4.48 on white
    scrim = Color(0xFF000000), surfaceBright = Color(0xFFF9F9FE), surfaceDim = Color(0xFFDAD9DF), surfaceContainer = Color(0xFFEEEDF3),
    surfaceContainerHigh = Color(0xFFE8E8ED), surfaceContainerHighest = Color(0xFFE2E2E7), surfaceContainerLow = Color(0xFFF3F3F8), surfaceContainerLowest = Color(0xFFFFFFFF),
)
internal val darkScheme = darkColorScheme(
    primary = Color(0xFFA8C8FF), onPrimary = Color(0xFF003061), primaryContainer = Color(0xFF004689), onPrimaryContainer = Color(0xFFD5E3FF),
    inversePrimary = Color(0xFF1B5EAC), secondary = Color(0xFFBDC7DC), onSecondary = Color(0xFF273141), secondaryContainer = Color(0xFF3D4758),
    onSecondaryContainer = Color(0xFFD9E3F8), tertiary = Color(0xFF81D5CD), onTertiary = Color(0xFF003734), tertiaryContainer = Color(0xFF00504B),
    onTertiaryContainer = Color(0xFF9DF2E9), background = Color(0xFF121317), onBackground = Color(0xFFE2E2E7), surface = Color(0xFF121317),
    onSurface = Color(0xFFE2E2E7), surfaceVariant = Color(0xFF43474E), onSurfaceVariant = Color(0xFFC4C6CF), surfaceTint = Color(0xFFA8C8FF),
    inverseSurface = Color(0xFFE2E2E7), inverseOnSurface = Color(0xFF2F3034), error = Color(0xFFFFB4AB), onError = Color(0xFF690005),
    errorContainer = Color(0xFF93000A), onErrorContainer = Color(0xFFFFDAD6), outline = Color(0xFF8E9199), outlineVariant = Color(0xFF43474E),
    scrim = Color(0xFF000000), surfaceBright = Color(0xFF38393D), surfaceDim = Color(0xFF121317), surfaceContainer = Color(0xFF1E2023),
    surfaceContainerHigh = Color(0xFF282A2E), surfaceContainerHighest = Color(0xFF333539), surfaceContainerLow = Color(0xFF1A1C1F), surfaceContainerLowest = Color(0xFF0C0E12),
)

/** What Material has no role for. */
@Immutable
internal data class Colors(
    val page: Color, val card: Color,
    val goodContainer: Color, val onGoodContainer: Color, val warnContainer: Color, val onWarnContainer: Color,
    /** Of charts. The order keeps neighbours apart also for people with a colour vision deficiency. */
    val lines: List<Color>,
)
internal val lightColors = Colors(
    page = lightScheme.surfaceContainerLow, card = lightScheme.surfaceContainerLowest,
    goodContainer = Color(0xFFA9F4AE), onGoodContainer = Color(0xFF00531F), warnContainer = Color(0xFFFFDDB2), onWarnContainer = Color(0xFF624000),
    lines = listOf(Color(0xFF257DE0), Color(0xFFF47230), Color(0xFF00B894), Color(0xFFF2A600), Color(0xFFEE7FAC), Color(0xFF008A17)),
)
internal val darkColors = Colors(
    page = darkScheme.surface, card = darkScheme.surfaceContainer,
    goodContainer = Color(0xFF00531F), onGoodContainer = Color(0xFFA9F4AE), warnContainer = Color(0xFF624000), onWarnContainer = Color(0xFFFFDDB2),
    lines = listOf(Color(0xFF338CED), Color(0xFFE76624), Color(0xFF00A888), Color(0xFFD28E05), Color(0xFFE24D8B), Color(0xFF0AAC23)),
)
private val LocalColors = staticCompositionLocalOf { lightColors }
internal val colors @Composable @ReadOnlyComposable get() = LocalColors.current

/** How something is. Always shown with a symbol and a word, never by colour alone. */
enum class Tone(@param:DrawableRes val symbol: Int) {
    NEUTRAL(R.drawable.sym_info), GOOD(R.drawable.sym_check_circle), BUSY(R.drawable.sym_sync), WARN(R.drawable.sym_warning), BAD(R.drawable.sym_error);

    val container @Composable get() = when (this) {
        NEUTRAL -> MaterialTheme.colorScheme.surfaceContainerHigh
        GOOD -> colors.goodContainer
        BUSY -> MaterialTheme.colorScheme.primaryContainer
        WARN -> colors.warnContainer
        BAD -> MaterialTheme.colorScheme.errorContainer
    }
    val content @Composable get() = when (this) {
        NEUTRAL -> MaterialTheme.colorScheme.onSurfaceVariant
        GOOD -> colors.onGoodContainer
        BUSY -> MaterialTheme.colorScheme.onPrimaryContainer
        WARN -> colors.onWarnContainer
        BAD -> MaterialTheme.colorScheme.onErrorContainer
    }
}

private val typography = Typography().run {
    copy(
        headlineSmall = headlineSmall.copy(fontWeight = FontWeight.SemiBold), titleLarge = titleLarge.copy(fontWeight = FontWeight.Medium),
        titleMedium = titleMedium.copy(fontWeight = FontWeight.SemiBold), titleSmall = titleSmall.copy(fontWeight = FontWeight.SemiBold),
    )
}

/** Digits of equal width, so that a changing number does not jump about. */
fun TextStyle.digits() = copy(fontFeatureSettings = "tnum")

internal tailrec fun Context.activity(): ComponentActivity? = when (this) {
    is ComponentActivity -> this
    is ContextWrapper -> baseContext.activity()
    else -> null
}

@Composable
fun SensBridgeTheme(appearance: Appearance, content: @Composable () -> Unit) {
    val dark = when (appearance) { Appearance.SYSTEM -> isSystemInDarkTheme(); Appearance.LIGHT -> false; Appearance.DARK -> true }
    val activity = LocalContext.current.activity()
    DisposableEffect(activity, dark) {
        // The symbols of the status bar must fit the app, which may differ from the phone's setting.
        val clear = Color.Transparent.toArgb()
        val style = if (dark) SystemBarStyle.dark(clear) else SystemBarStyle.light(clear, clear)
        activity?.enableEdgeToEdge(style, style)
        onDispose {}
    }
    CompositionLocalProvider(LocalColors provides if (dark) darkColors else lightColors) {
        MaterialTheme(if (dark) darkScheme else lightScheme, typography = typography, content = content)
    }
}
