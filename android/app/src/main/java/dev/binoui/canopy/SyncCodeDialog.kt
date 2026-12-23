package dev.binoui.canopy

import android.Manifest
import android.content.pm.PackageManager
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.SecureFlagPolicy
import androidx.lifecycle.compose.LifecycleResumeEffect
import com.google.zxing.BarcodeFormat
import com.google.zxing.WriterException
import com.google.zxing.common.BitMatrix
import com.google.zxing.qrcode.QRCodeWriter
import com.journeyapps.barcodescanner.BarcodeView
import com.journeyapps.barcodescanner.CameraPreview
import com.journeyapps.barcodescanner.DefaultDecoderFactory
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import uniffi.canopy_android.BrowserException
import uniffi.canopy_android.SyncCodeAction
import uniffi.canopy_android.SyncCodePreview
import uniffi.canopy_android.SyncNotice
import uniffi.canopy_android.SyncPasswordReason
import uniffi.canopy_android.SyncRequest
import uniffi.canopy_android.SyncState
import uniffi.canopy_android.SyncStatus

internal fun SyncCodePreview.Pairing.request(state: SyncState): SyncRequest =
    if (state is SyncState.NeedsPassword && state.reason != SyncPasswordReason.COPIED_PROFILE) {
        SyncRequest.UnlockWithCode(code)
    } else {
        SyncRequest.JoinWithCode(server, code)
    }

internal fun SyncCodePreview.Replacement.request(current: String, saved: Boolean): SyncRequest.RotateCode? =
    if (saved) SyncRequest.RotateCode(current, code) else null

@Composable
internal fun SyncCodeDialog(
    action: SyncCodeAction,
    status: SyncStatus,
    requestError: String?,
    previewCode: suspend (SyncCodeAction, String) -> SyncCodePreview,
    onRequest: (SyncRequest) -> Unit,
    onCopySecret: (String) -> Unit,
    onDismiss: () -> Unit,
) {
    var current by remember { mutableStateOf("") }
    var preview by remember { mutableStateOf<SyncCodePreview?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var checking by remember { mutableStateOf(false) }
    var saved by remember { mutableStateOf(false) }
    var submitted by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val working = status.state is SyncState.Working
    val oneTime = action == SyncCodeAction.SHOW_QR && status.account?.email != null
    val title = when (action) {
        SyncCodeAction.SCAN -> "Scan QR code"
        SyncCodeAction.SHOW_QR -> "Show pairing QR code"
        SyncCodeAction.REPLACE -> "Replace sync code"
    }

    fun check(input: String) {
        if (checking) return
        checking = true
        error = null
        scope.launch {
            try {
                preview = previewCode(action, input)
                if (action == SyncCodeAction.SHOW_QR) current = ""
            } catch (failure: BrowserException) {
                error = failure.message ?: "Check your sync code."
            } finally {
                checking = false
            }
        }
    }

    LaunchedEffect(oneTime) {
        if (oneTime) check("")
    }

    LaunchedEffect(status.notice, submitted) {
        if (submitted && status.notice == SyncNotice.PasswordChanged) onDismiss()
    }

    if (preview is SyncCodePreview.Qr) {
        LaunchedEffect(Unit) {
            delay(60_000)
            onDismiss()
        }
        LifecycleResumeEffect(Unit) {
            onPauseOrDispose { preview = null }
        }
    }

    AlertDialog(
        properties = DialogProperties(securePolicy = SecureFlagPolicy.SecureOn),
        onDismissRequest = onDismiss,
        title = { Text(if (preview is SyncCodePreview.Pairing || preview is SyncCodePreview.EmailPairing) "Confirm server" else title) },
        text = {
            Column(
                Modifier.verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                when (val result = preview) {
                    null -> when {
                        checking -> CircularProgressIndicator()
                        oneTime -> Text("Generate a one-time QR code for your other device.")
                        action == SyncCodeAction.SCAN -> if (error == null) {
                            Text("Center the QR code from your other device in the camera view.")
                            SyncCamera(onScan = ::check, onError = { error = it })
                        }
                        else -> {
                            Text("Enter the code you saved for ${status.account?.server}.")
                            SyncSecretField(
                                label = "Current sync code",
                                value = current,
                                onChange = {
                                    current = it
                                    error = null
                                },
                                onDone = { if (current.isNotBlank()) check(current) },
                            )
                        }
                    }
                    is SyncCodePreview.EmailPairing -> {
                        Text(result.email, style = MaterialTheme.typography.titleMedium)
                        Text(result.server, style = MaterialTheme.typography.titleMedium)
                        Text("Only join your own account. This shares saved passwords and browsing data. The QR works once and expires in one minute.")
                    }
                    is SyncCodePreview.Pairing -> {
                        Text(result.server, style = MaterialTheme.typography.titleMedium)
                        Text("Only continue if this is your server and you scanned your own device. Sync includes saved logins and browsing data.")
                    }
                    is SyncCodePreview.Qr -> {
                        if (oneTime) {
                            Text("Only scan with your own device. This QR shares synced data, including passwords. It works once and expires in one minute.")
                        } else Text("Scan with Canopy on your other device. This screen closes after one minute. Anyone with a copy can join until you replace the code.")
                        PairingQr(result.text)
                    }
                    is SyncCodePreview.Replacement -> {
                        Text("Save the new code with ${status.account?.server}. Keep both codes until Canopy confirms the change.")
                        SyncSecretCard(
                            title = "New sync code",
                            description = "Replacing the code signs out all other devices. Your synced data stays intact.",
                            secret = result.code,
                            copyLabel = "Copy code",
                            actionLabel = "Cancel",
                            actionEnabled = !working,
                            onCopy = { onCopySecret(result.code) },
                            onAction = onDismiss,
                        )
                        SavedSyncCodeCheckbox(saved, enabled = !working) { saved = it }
                        if (submitted) {
                            val failure = (status.state as? SyncState.Failed)?.message ?: requestError
                            if (failure != null) Text(failure, color = MaterialTheme.colorScheme.error)
                        }
                    }
                }
                error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
            }
        },
        dismissButton = {
            if (preview !is SyncCodePreview.Replacement) {
                TextButton(onClick = onDismiss) {
                    Text(if (preview is SyncCodePreview.Qr) "Done" else "Cancel")
                }
            }
        },
        confirmButton = {
            when (val result = preview) {
                null -> if (action != SyncCodeAction.SCAN) {
                    Button(onClick = { check(current) }, enabled = (oneTime || current.isNotBlank()) && !checking) {
                        Text(if (action == SyncCodeAction.REPLACE) "Generate new code" else "Show QR code")
                    }
                } else if (error != null) {
                    TextButton(onClick = { error = null }) { Text("Try again") }
                }
                is SyncCodePreview.EmailPairing, is SyncCodePreview.Pairing -> {
                    val request = if (result is SyncCodePreview.EmailPairing) {
                        SyncRequest.JoinPairing(result.text)
                    } else {
                        (result as SyncCodePreview.Pairing).request(status.state)
                    }
                    Button(
                        onClick = {
                            onDismiss()
                            onRequest(request)
                        },
                        enabled = !working,
                    ) {
                        Text(if (request is SyncRequest.UnlockWithCode) "Unlock" else "Join sync")
                    }
                }
                is SyncCodePreview.Replacement -> {
                    val request = result.request(current, saved)
                    val pending = submitted && status.state !is SyncState.Failed && requestError == null
                    Button(
                        onClick = {
                            submitted = true
                            request?.let(onRequest)
                        },
                        enabled = request != null && !working && !pending && status.notice != SyncNotice.PasswordChanged,
                    ) {
                        Text(if (working) "Changing…" else "Replace sync code")
                    }
                }
                is SyncCodePreview.Qr -> Unit
            }
        },
    )
}

internal fun pairingMatrix(text: String): BitMatrix? = try {
    QRCodeWriter().encode(text, BarcodeFormat.QR_CODE, 0, 0)
} catch (_: WriterException) {
    null
}

@Composable
private fun PairingQr(text: String) {
    val matrix = remember(text) { pairingMatrix(text) }
    if (matrix == null) {
        Text("The server URL is too long for a QR code. Enter the URL and code on your other device.")
        return
    }
    Canvas(Modifier.fillMaxWidth().aspectRatio(1f)) {
        drawRect(Color.White)
        val unit = (size.minDimension.toInt() / matrix.width).toFloat()
        val margin = ((size.minDimension - unit * matrix.width) / 2).toInt()
        for (y in 0 until matrix.height) {
            for (x in 0 until matrix.width) {
                if (matrix[x, y]) {
                    drawRect(Color.Black, Offset(margin + x * unit, margin + y * unit), Size(unit, unit))
                }
            }
        }
    }
}

@Composable
private fun SyncCamera(onScan: (String) -> Unit, onError: (String) -> Unit) {
    val context = LocalContext.current
    var granted by remember {
        mutableStateOf(context.checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED)
    }
    val permission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
        granted = it
        if (!it) onError("Allow camera access to scan, or enter your sync code manually.")
    }
    if (!granted) {
        LaunchedEffect(Unit) { permission.launch(Manifest.permission.CAMERA) }
        return
    }
    val camera = remember(context) {
        BarcodeView(context).apply {
            decoderFactory = DefaultDecoderFactory(listOf(BarcodeFormat.QR_CODE))
            addStateListener(object : CameraPreview.StateListener {
                override fun cameraError(error: Exception) = onError("Camera unavailable. Enter your sync code manually.")
                override fun previewSized() = Unit
                override fun previewStarted() = Unit
                override fun previewStopped() = Unit
                override fun cameraClosed() = Unit
            })
        }
    }
    AndroidView(factory = { camera }, modifier = Modifier.fillMaxWidth().aspectRatio(1f))
    LifecycleResumeEffect(camera) {
        camera.decodeSingle { onScan(it.text) }
        camera.resume()
        onPauseOrDispose {
            camera.stopDecoding()
            camera.pause()
        }
    }
}
