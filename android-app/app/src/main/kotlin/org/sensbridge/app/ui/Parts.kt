package org.sensbridge.app.ui

import android.content.Intent
import android.net.Uri
import android.provider.Settings
import androidx.annotation.DrawableRes
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilterChipDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.VerticalDivider
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import org.sensbridge.app.R

internal val groupShape = RoundedCornerShape(20.dp)
private val rowShape = RoundedCornerShape(4.dp)

/** Decorative unless [says] names it. */
@Composable
fun Symbol(@DrawableRes id: Int, modifier: Modifier = Modifier, says: String? = null, color: Color = LocalContentColor.current) =
    Icon(painterResource(id), says, modifier, color)

/** Lines stay short enough to read on a tablet; the edges still scroll. The last row can be moved above a message or button at the bottom. */
@Composable
fun Page(content: LazyListScope.() -> Unit) = BoxWithConstraints(Modifier.fillMaxSize()) {
    val side = maxOf(16.dp, (maxWidth - 640.dp) / 2)
    LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(side, 8.dp, side, 96.dp), verticalArrangement = Arrangement.spacedBy(20.dp), content = content)
}

@Composable
private fun Heading(text: String) = Text(
    text, Modifier.padding(horizontal = 16.dp).semantics { heading() }, MaterialTheme.colorScheme.primary, style = MaterialTheme.typography.titleSmall,
)

/** A card with free content. */
@Composable
fun Section(title: String?, content: @Composable ColumnScope.() -> Unit) = Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
    title?.let { Heading(it) }
    Surface(Modifier.fillMaxWidth(), groupShape, colors.card) {
        Column(Modifier.padding(16.dp), Arrangement.spacedBy(12.dp), content = content)
    }
}

/** A list of rows, see [Item]. */
@Composable
fun Group(title: String?, hint: String? = null, content: @Composable ColumnScope.() -> Unit) = Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
    title?.let { Heading(it) }
    hint?.let { Hint(it, Modifier.padding(horizontal = 16.dp)) }
    Column(Modifier.fillMaxWidth().clip(groupShape), Arrangement.spacedBy(2.dp), content = content)
}

@Composable
private fun Badge(@DrawableRes symbol: Int, active: Boolean) = Box(
    Modifier.size(40.dp).background(if (active) MaterialTheme.colorScheme.primaryContainer else MaterialTheme.colorScheme.surfaceContainerHigh, CircleShape), Alignment.Center,
) { Symbol(symbol, color = if (active) MaterialTheme.colorScheme.onPrimaryContainer else MaterialTheme.colorScheme.onSurfaceVariant) }

/** One row of a [Group]. [touch] makes it something to tap; [below] has the full width. */
@Composable
fun Item(
    title: String, detail: String? = null, @DrawableRes symbol: Int? = null, touch: Modifier.() -> Modifier = { this }, active: Boolean = false, danger: Boolean = false, enabled: Boolean = true,
    chip: (@Composable () -> Unit)? = null, below: (@Composable ColumnScope.() -> Unit)? = null, leading: (@Composable () -> Unit)? = null, trailing: (@Composable () -> Unit)? = null,
) = Surface(Modifier.fillMaxWidth(), rowShape, colors.card) {
    val fade = if (enabled) 1f else 0.38f
    Column {
        Row(Modifier.touch().fillMaxWidth().heightIn(min = 64.dp).padding(16.dp, 12.dp), Arrangement.spacedBy(16.dp), Alignment.CenterVertically) {
            leading?.invoke() ?: symbol?.let { Badge(it, active) }
            Column(Modifier.weight(1f), Arrangement.spacedBy(2.dp)) {
                Text(title, color = (if (danger) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurface).copy(alpha = fade), style = MaterialTheme.typography.bodyLarge)
                detail?.let { Text(it, color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = fade), style = MaterialTheme.typography.bodyMedium) }
                chip?.let { Box(Modifier.padding(top = 4.dp)) { it() } }
            }
            trailing?.invoke()
        }
        below?.let { Column(Modifier.padding(16.dp, 0.dp, 16.dp, 16.dp), Arrangement.spacedBy(8.dp), content = it) }
    }
}

/** Leads to another screen. */
@Composable
fun LinkItem(
    title: String, detail: String? = null, @DrawableRes symbol: Int? = null, active: Boolean = false, chip: (@Composable () -> Unit)? = null,
    below: (@Composable ColumnScope.() -> Unit)? = null, open: () -> Unit,
) = Item(title, detail, symbol, { clickable(role = Role.Button, onClick = open) }, active, chip = chip, below = below) {
    Symbol(R.drawable.sym_chevron_right, color = MaterialTheme.colorScheme.onSurfaceVariant)
}

/** Does something at once. */
@Composable
fun ActionItem(title: String, detail: String? = null, @DrawableRes symbol: Int, danger: Boolean = false, enabled: Boolean = true, act: () -> Unit) =
    Item(title, detail, symbol, { clickable(enabled, role = Role.Button, onClick = act) }, danger = danger, enabled = enabled)

/** The whole row switches. With [open], only the switch does and the rest leads to details. */
@Composable
fun SwitchItem(
    title: String, detail: String? = null, @DrawableRes symbol: Int? = null, on: Boolean, enabled: Boolean = true, open: (() -> Unit)? = null,
    below: (@Composable ColumnScope.() -> Unit)? = null, change: (Boolean) -> Unit,
) = if (open == null) Item(title, detail, symbol, { toggleable(on, enabled = enabled, role = Role.Switch, onValueChange = change) }, on, enabled = enabled, below = below) { Switch(on, null, enabled = enabled) }
else Surface(Modifier.fillMaxWidth(), rowShape, colors.card) {
    Column {
        Row(Modifier.height(IntrinsicSize.Min), verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.weight(1f)) { Item(title, detail, symbol, { clickable(onClickLabel = "Show details", role = Role.Button, onClick = open) }, on) }
            VerticalDivider(Modifier.fillMaxHeight().padding(vertical = 16.dp))
            Switch(on, change, Modifier.padding(horizontal = 16.dp).semantics { contentDescription = title }, enabled = enabled)
        }
        below?.let { Column(Modifier.padding(16.dp, 0.dp, 16.dp, 16.dp), Arrangement.spacedBy(8.dp), content = it) }
    }
}

@Composable
fun CheckItem(title: String, on: Boolean, change: (Boolean) -> Unit) =
    Item(title, touch = { toggleable(on, role = Role.Checkbox, onValueChange = change) }, leading = { Checkbox(on, null) })

@Composable
fun RadioItem(title: String, detail: String?, on: Boolean, choose: () -> Unit) =
    Item(title, detail, touch = { selectable(on, role = Role.RadioButton, onClick = choose) }, leading = { RadioButton(on, null) })

/** A few short choices next to each other. */
@Composable
fun <T> Choices(title: String?, all: List<T>, chosen: T, label: (T) -> String, enabled: (T) -> Boolean = { true }, choose: (T) -> Unit) = Column {
    title?.let { Text(it, style = MaterialTheme.typography.bodyLarge) }
    FlowRow(Modifier.selectableGroup(), Arrangement.spacedBy(8.dp)) {
        all.forEach { x ->
            FilterChip(
                x == chosen, { choose(x) }, { Text(label(x)) }, Modifier.semantics { role = Role.RadioButton }, enabled(x),
                leadingIcon = if (x == chosen) { { Symbol(R.drawable.sym_check, Modifier.size(FilterChipDefaults.IconSize)) } } else null,
            )
        }
    }
}

@Composable
fun StatusChip(text: String, tone: Tone, @DrawableRes symbol: Int = tone.symbol) = Row(
    Modifier.background(tone.container, CircleShape).padding(8.dp, 4.dp, 12.dp, 4.dp), Arrangement.spacedBy(6.dp), Alignment.CenterVertically,
) {
    Symbol(symbol, Modifier.size(16.dp), color = tone.content)
    Text(text, color = tone.content, style = MaterialTheme.typography.labelLarge)
}

/** A long value moves below its name instead of squeezing it. */
@Composable
fun Fact(name: String, value: String?) = FlowRow(Modifier.fillMaxWidth().semantics(mergeDescendants = true) {}, Arrangement.SpaceBetween) {
    Text(name, Modifier.padding(end = 16.dp), color = MaterialTheme.colorScheme.onSurfaceVariant)
    Text(value ?: "not reported", fontWeight = FontWeight.Medium)
}

/** Figures that matter at a glance, two or three beside each other. */
@Composable
fun Figures(vararg all: Pair<String, String>) {
    val columns = if (LocalDensity.current.fontScale > 1.3f) 1 else if (all.size % 3 == 0) 3 else 2
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        all.toList().chunked(columns).forEach { line ->
            Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(12.dp)) {
                line.forEach { (name, value) ->
                    Column(Modifier.weight(1f).semantics(mergeDescendants = true) {}) {
                        Text(name, color = MaterialTheme.colorScheme.onSurfaceVariant, style = MaterialTheme.typography.bodySmall)
                        Text(value, style = MaterialTheme.typography.titleMedium.digits())
                    }
                }
                repeat(columns - line.size) { Spacer(Modifier.weight(1f)) }
            }
        }
    }
}

@Composable
fun Hint(text: String, modifier: Modifier = Modifier) = Text(text, modifier, MaterialTheme.colorScheme.onSurfaceVariant, style = MaterialTheme.typography.bodyMedium)

@Composable
fun Problem(text: String) = Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
    Symbol(R.drawable.sym_error, Modifier.size(20.dp), color = MaterialTheme.colorScheme.error)
    Text(text, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodyMedium)
}

/** Generated data must never be taken for a measurement. */
@Composable
fun Simulated() = StatusChip("Simulated, not measured", Tone.WARN)

/** For a place where nothing is yet: says what to do about it. */
@Composable
fun Empty(@DrawableRes symbol: Int, title: String, text: String, actions: @Composable ColumnScope.() -> Unit = {}) = Surface(Modifier.fillMaxWidth(), groupShape, colors.card) {
    Column(Modifier.padding(24.dp, 32.dp), Arrangement.spacedBy(12.dp), Alignment.CenterHorizontally) {
        Box(Modifier.size(72.dp).background(MaterialTheme.colorScheme.primaryContainer, CircleShape), Alignment.Center) {
            Symbol(symbol, Modifier.size(32.dp), color = MaterialTheme.colorScheme.onPrimaryContainer)
        }
        Text(title, Modifier.semantics { heading() }, textAlign = TextAlign.Center, style = MaterialTheme.typography.titleLarge)
        Text(text, Modifier.widthIn(max = 400.dp), MaterialTheme.colorScheme.onSurfaceVariant, textAlign = TextAlign.Center, style = MaterialTheme.typography.bodyMedium)
        actions()
    }
}

@Composable
private fun Inside(text: String, @DrawableRes symbol: Int?) {
    symbol?.let { Symbol(it, Modifier.size(ButtonDefaults.IconSize)); Spacer(Modifier.width(ButtonDefaults.IconSpacing)) }
    Text(text)
}

/** The one thing to do on a screen or card. */
@Composable
fun MainButton(text: String, modifier: Modifier = Modifier, @DrawableRes symbol: Int? = null, enabled: Boolean = true, stops: Boolean = false, act: () -> Unit) = Button(
    act, modifier.heightIn(min = 48.dp), enabled,
    colors = if (stops) ButtonDefaults.buttonColors(MaterialTheme.colorScheme.error, MaterialTheme.colorScheme.onError) else ButtonDefaults.buttonColors(),
) { Inside(text, symbol) }

@Composable
fun SideButton(text: String, modifier: Modifier = Modifier, @DrawableRes symbol: Int? = null, enabled: Boolean = true, act: () -> Unit) =
    OutlinedButton(act, modifier.heightIn(min = 48.dp), enabled) { Inside(text, symbol) }

@Composable
fun Working(text: String) = Row(Modifier.semantics(mergeDescendants = true) {}, Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
    CircularProgressIndicator(Modifier.size(24.dp), strokeWidth = 3.dp)
    Hint(text)
}

@Composable
fun Confirm(title: String, text: String, action: String, dismiss: () -> Unit, danger: Boolean = false, confirm: () -> Unit) = AlertDialog(
    onDismissRequest = dismiss,
    title = { Text(title) },
    text = { Text(text) },
    confirmButton = {
        TextButton({ dismiss(); confirm() }, colors = if (danger) ButtonDefaults.textButtonColors(contentColor = MaterialTheme.colorScheme.error) else ButtonDefaults.textButtonColors()) { Text(action) }
    },
    dismissButton = { TextButton(dismiss) { Text("Cancel") } },
)

/** After a second refusal Android does not ask any more; without this a tap would do nothing. */
@Composable
fun Blocked(what: String, dismiss: () -> Unit) {
    val context = LocalContext.current
    Confirm("Allow the $what", "SensBridge may not use the $what now. To change it, open the settings, then \"Permissions\".", "Open settings", dismiss) {
        context.startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", context.packageName, null)))
    }
}
