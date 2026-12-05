package org.maplibre.mln.example.compose

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp

/** The app: the map, with a picker of its style, and its progress or failure over it. */
@Composable
fun MapApp() {
    val state = rememberMapState()
    // The controls match the map: dark over a dark style.
    val dark = state.style?.dark ?: isSystemInDarkTheme()
    MaterialTheme(colorScheme = if (dark) darkColorScheme() else lightColorScheme()) {
        Surface(Modifier.fillMaxSize()) {
            Box(Modifier.fillMaxSize()) {
                MapView(state, Modifier.fillMaxSize())
                state.catalog?.let { catalog ->
                    StylePicker(
                        catalog = catalog,
                        selected = state.style,
                        onSelect = state::select,
                        modifier = Modifier.align(Alignment.TopStart).safeDrawingPadding().padding(12.dp),
                    )
                }
                StatusBanner(
                    status = state.status,
                    modifier = Modifier.align(Alignment.BottomCenter).safeDrawingPadding().padding(24.dp),
                )
            }
        }
    }
}

/** A button that names [selected], and opens a menu of the catalog's styles. */
@Composable
private fun StylePicker(
    catalog: StyleCatalog,
    selected: MapStyle?,
    onSelect: (MapStyle) -> Unit,
    modifier: Modifier = Modifier,
) {
    var expanded by remember { mutableStateOf(false) }
    Box(modifier) {
        FilledTonalButton(onClick = { expanded = true }) {
            Text("${selected?.name ?: "Style"} ▾")
        }
        DropdownMenu(expanded = expanded, onDismissRequest = { expanded = false }) {
            for (style in catalog.styles) {
                DropdownMenuItem(
                    text = {
                        Column {
                            val weight = if (style == selected) FontWeight.Bold else FontWeight.Normal
                            Text(style.name, fontWeight = weight)
                            Text(style.provider, style = MaterialTheme.typography.labelSmall)
                        }
                    },
                    onClick = {
                        expanded = false
                        onSelect(style)
                    },
                )
            }
        }
    }
}

/** The map's progress or failure, and nothing once it's ready. */
@Composable
private fun StatusBanner(
    status: MapStatus,
    modifier: Modifier = Modifier,
) {
    val (message, failed) =
        when (status) {
            is MapStatus.Loading -> status.message to false
            is MapStatus.Failed -> status.message to true
            MapStatus.Ready -> return
        }
    val colors = MaterialTheme.colorScheme
    Surface(
        modifier = modifier.widthIn(max = 480.dp),
        shape = MaterialTheme.shapes.medium,
        color = if (failed) colors.errorContainer else colors.surfaceContainerHigh,
        contentColor = if (failed) colors.onErrorContainer else colors.onSurface,
        tonalElevation = 2.dp,
    ) {
        Text(message, Modifier.padding(horizontal = 16.dp, vertical = 10.dp))
    }
}
