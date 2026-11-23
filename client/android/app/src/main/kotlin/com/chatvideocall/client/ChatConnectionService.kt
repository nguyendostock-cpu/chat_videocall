package com.chatvideocall.client

import android.content.ComponentName
import android.content.Context
import android.net.Uri
import android.os.Bundle
import android.telecom.CallAudioState
import android.telecom.Connection
import android.telecom.ConnectionRequest
import android.telecom.ConnectionService
import android.telecom.DisconnectCause
import android.telecom.PhoneAccount
import android.telecom.PhoneAccountHandle
import android.telecom.TelecomManager
import android.util.Log
import java.util.concurrent.ConcurrentHashMap

/**
 * Self-managed Android Telecom ConnectionService that coordinates audio focus and hold state
 * with regular SIM (PSTN/GSM) calls so cellular calls preempt VoIP cleanly without audio fights.
 */
class ChatConnectionService : ConnectionService() {

  override fun onCreateIncomingConnection(
    connectionManagerPhoneAccount: PhoneAccountHandle?,
    request: ConnectionRequest?,
  ): Connection {
    val callId = request?.extras?.getString(EXTRA_CALL_ID).orEmpty().ifEmpty { "unknown" }
    val callerName = request?.extras?.getString(EXTRA_CALLER_NAME).orEmpty().ifEmpty { "Incoming Call" }
    return registerConnection(callId, callerName, isOutgoing = false)
  }

  override fun onCreateOutgoingConnection(
    connectionManagerPhoneAccount: PhoneAccountHandle?,
    request: ConnectionRequest?,
  ): Connection {
    val callId = request?.extras?.getString(EXTRA_CALL_ID).orEmpty().ifEmpty { "unknown" }
    val callerName = request?.extras?.getString(EXTRA_CALLER_NAME).orEmpty().ifEmpty { "Outgoing Call" }
    return registerConnection(callId, callerName, isOutgoing = true)
  }

  override fun onCreateIncomingConnectionFailed(
    connectionManagerPhoneAccount: PhoneAccountHandle?,
    request: ConnectionRequest?,
  ) {
    val callId = request?.extras?.getString(EXTRA_CALL_ID).orEmpty()
    Log.w(TAG, "Telecom rejected incoming self-managed call")
    AndroidCallChannel.emitEvent(
      mapOf(
        "type" to "telecom_disconnected",
        "callId" to callId,
        "reason" to "telecom_rejected",
      )
    )
  }

  override fun onCreateOutgoingConnectionFailed(
    connectionManagerPhoneAccount: PhoneAccountHandle?,
    request: ConnectionRequest?,
  ) {
    val callId = request?.extras?.getString(EXTRA_CALL_ID).orEmpty()
    Log.w(TAG, "Telecom rejected outgoing self-managed call")
    AndroidCallChannel.emitEvent(
      mapOf(
        "type" to "telecom_disconnected",
        "callId" to callId,
        "reason" to "telecom_rejected",
      )
    )
  }

  private fun registerConnection(
    callId: String,
    callerName: String,
    isOutgoing: Boolean,
  ): ChatCallConnection {
    val connection = ChatCallConnection(callId).apply {
      connectionProperties = Connection.PROPERTY_SELF_MANAGED
      connectionCapabilities = Connection.CAPABILITY_SUPPORT_HOLD or
        Connection.CAPABILITY_HOLD or
        Connection.CAPABILITY_MUTE
      audioModeIsVoip = true
      setCallerDisplayName(callerName, TelecomManager.PRESENTATION_ALLOWED)
      setAddress(Uri.fromParts("sip", callId, null), TelecomManager.PRESENTATION_ALLOWED)
      if (isOutgoing) {
        setDialing()
      } else {
        setRinging()
      }
    }
    activeConnections[callId] = connection
    return connection
  }

  class ChatCallConnection(private val callId: String) : Connection() {

    override fun onShowIncomingCallUi() {
      AndroidCallChannel.emitEvent(
        mapOf(
          "type" to "telecom_show_incoming_ui",
          "callId" to callId,
        )
      )
    }

    override fun onAnswer() {
      setActive()
      AndroidCallChannel.emitEvent(
        mapOf(
          "type" to "call_accepted",
          "callId" to callId,
        )
      )
    }

    override fun onReject() {
      finishConnection(DisconnectCause.REJECTED, "declined")
    }

    override fun onDisconnect() {
      finishConnection(DisconnectCause.LOCAL, "normal")
    }

    override fun onAbort() {
      finishConnection(DisconnectCause.CANCELED, "aborted")
    }

    /**
     * Triggered by Android Telecom when an incoming/active SIM (PSTN/GSM) call takes priority.
     * Immediately places this VoIP call on hold and notifies Flutter/WebRTC to yield audio.
     */
    override fun onHold() {
      setOnHold()
      AndroidCallChannel.emitEvent(
        mapOf(
          "type" to "telecom_hold",
          "callId" to callId,
          "reason" to "sim_call_preemption",
        )
      )
    }

    override fun onUnhold() {
      setActive()
      AndroidCallChannel.emitEvent(
        mapOf(
          "type" to "telecom_unhold",
          "callId" to callId,
        )
      )
    }

    override fun onCallAudioStateChanged(state: CallAudioState?) {
      if (state == null) return
      AndroidCallChannel.emitEvent(
        mapOf(
          "type" to "telecom_audio_state",
          "callId" to callId,
          "muted" to state.isMuted,
          "route" to state.route,
        )
      )
    }

    fun finishConnection(causeCode: Int, reason: String) {
      activeConnections.remove(callId)
      setDisconnected(DisconnectCause(causeCode))
      destroy()
      AndroidCallChannel.emitEvent(
        mapOf(
          "type" to "telecom_disconnected",
          "callId" to callId,
          "reason" to reason,
        )
      )
    }
  }

  companion object {
    private const val TAG = "ChatConnectionService"
    private const val PHONE_ACCOUNT_ID = "chat_videocall_self_managed"
    const val EXTRA_CALL_ID = "extra_call_id"
    const val EXTRA_CALLER_NAME = "extra_caller_name"

    private val activeConnections = ConcurrentHashMap<String, ChatCallConnection>()

    fun ensurePhoneAccountRegistered(context: Context): PhoneAccountHandle? {
      val telecom = context.getSystemService(TelecomManager::class.java) ?: return null
      val handle = PhoneAccountHandle(
        ComponentName(context, ChatConnectionService::class.java),
        PHONE_ACCOUNT_ID,
      )
      val account = PhoneAccount.builder(handle, "Chat & Video Call")
        .setCapabilities(PhoneAccount.CAPABILITY_SELF_MANAGED)
        .build()
      return try {
        telecom.registerPhoneAccount(account)
        handle
      } catch (e: SecurityException) {
        Log.w(TAG, "Unable to register self-managed PhoneAccount")
        null
      }
    }

    fun registerCall(
      context: Context,
      callId: String,
      callerName: String,
      isOutgoing: Boolean,
    ): Boolean {
      val telecom = context.getSystemService(TelecomManager::class.java) ?: return false
      val handle = ensurePhoneAccountRegistered(context) ?: return false
      val extras = Bundle().apply {
        putString(EXTRA_CALL_ID, callId)
        putString(EXTRA_CALLER_NAME, callerName)
      }
      return try {
        if (isOutgoing) {
          val callExtras = Bundle().apply {
            putParcelable(TelecomManager.EXTRA_PHONE_ACCOUNT_HANDLE, handle)
            putBundle(TelecomManager.EXTRA_OUTGOING_CALL_EXTRAS, extras)
          }
          telecom.placeCall(Uri.fromParts("sip", callId, null), callExtras)
        } else {
          telecom.addNewIncomingCall(handle, extras)
        }
        true
      } catch (e: SecurityException) {
        Log.w(TAG, "Telecom call registration denied by permission")
        false
      }
    }

    fun endCall(callId: String, reason: String = "normal"): Boolean {
      val connection = activeConnections[callId] ?: return false
      val cause = when (reason.lowercase()) {
        "declined", "rejected" -> DisconnectCause.REJECTED
        "remote_ended" -> DisconnectCause.REMOTE
        "missed", "timeout" -> DisconnectCause.MISSED
        else -> DisconnectCause.LOCAL
      }
      connection.finishConnection(cause, reason)
      return true
    }
  }
}
