package me.whynbnb.ordo

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.IBinder

/** 前台服务：在通知栏显示后台传输队列的进度。 */
class TransferService : Service() {

    private var title: String = ""
    private var text: String = ""

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        ensureChannel()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        ensureChannel()
        if (intent?.action == ACTION_STOP) {
            synchronized(lock) {
                pendingStarts = (pendingStarts - 1).coerceAtLeast(0)
                stopRequested = false
                foregroundStarted = false
            }
            stopForeground(STOP_FOREGROUND_REMOVE)
            stopSelf()
            return START_NOT_STICKY
        }
        synchronized(lock) {
            pendingStarts = (pendingStarts - 1).coerceAtLeast(0)
        }
        intent?.getStringExtra(EXTRA_TITLE)?.let { title = it }
        intent?.getStringExtra(EXTRA_TEXT)?.let { text = it }
        val progress = intent?.getIntExtra(EXTRA_PROGRESS, 0) ?: 0
        // 必须在任何停止逻辑之前调用 startForeground，否则 Android 会认为
        // startForegroundService() 没有按时转入前台并杀死进程。
        startForeground(NOTIFICATION_ID, buildNotification(progress))
        var stopNow = false
        synchronized(lock) {
            foregroundStarted = true
            if (stopRequested && pendingStarts == 0) {
                stopRequested = false
                foregroundStarted = false
                stopNow = true
            }
        }
        if (stopNow) {
            stopForeground(STOP_FOREGROUND_REMOVE)
            stopSelf()
        }
        return START_NOT_STICKY
    }

    override fun onDestroy() {
        synchronized(lock) {
            pendingStarts = 0
            foregroundStarted = false
            stopRequested = false
        }
        super.onDestroy()
    }

    private fun ensureChannel() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        val manager = getSystemService(NotificationManager::class.java) ?: return
        if (manager.getNotificationChannel(CHANNEL_ID) == null) {
            manager.createNotificationChannel(
                NotificationChannel(
                    CHANNEL_ID,
                    "文件传输",
                    NotificationManager.IMPORTANCE_LOW,
                )
            )
        }
    }

    private fun buildNotification(progress: Int): Notification {
        val contentIntent = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MainActivity::class.java)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val builder = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            Notification.Builder(this, CHANNEL_ID)
        } else {
            Notification.Builder(this)
        }
        builder
            .setSmallIcon(R.mipmap.ic_launcher)
            .setContentTitle(title.ifEmpty { "安序 · 正在传输" })
            .setContentText(text)
            .setContentIntent(contentIntent)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
        if (progress >= 0) {
            builder.setProgress(100, progress.coerceIn(0, 100), false)
        } else {
            builder.setProgress(0, 0, true)
        }
        return builder.build()
    }

    companion object {
        private const val CHANNEL_ID = "ordo_transfer"
        private const val NOTIFICATION_ID = 0x0A0E
        private const val ACTION_STOP = "me.whynbnb.ordo.TRANSFER_STOP"
        private const val EXTRA_TITLE = "title"
        private const val EXTRA_TEXT = "text"
        private const val EXTRA_PROGRESS = "progress"

        private val lock = Any()

        /** 已调用 startForegroundService 但尚未在 onStartCommand 中处理的次数。 */
        private var pendingStarts = 0
        private var foregroundStarted = false
        private var stopRequested = false

        /** 更新（或启动）传输通知；`progress` 为 0..100，-1 表示不确定。 */
        fun update(context: Context, title: String, text: String, progress: Int) {
            val intent = Intent(context, TransferService::class.java).apply {
                putExtra(EXTRA_TITLE, title)
                putExtra(EXTRA_TEXT, text)
                putExtra(EXTRA_PROGRESS, progress)
            }
            try {
                synchronized(lock) {
                    stopRequested = false
                    pendingStarts++
                }
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                    context.startForegroundService(intent)
                } else {
                    context.startService(intent)
                }
            } catch (_: Exception) {
                // 后台启动前台服务受限时忽略。
                synchronized(lock) {
                    pendingStarts = (pendingStarts - 1).coerceAtLeast(0)
                }
            }
        }

        fun stop(context: Context) {
            val shouldStop: Boolean
            synchronized(lock) {
                stopRequested = true
                // 如果还有尚未进入 onStartCommand 的启动请求，先交给 onStartCommand
                // 调用 startForeground 后再自行停止；
                // 若此时直接 stopService，会触发
                // ForegroundServiceDidNotStartInTimeException。
                if (pendingStarts == 0) {
                    stopRequested = false
                    foregroundStarted = false
                    shouldStop = true
                } else {
                    shouldStop = false
                }
            }
            if (!shouldStop) return
            try {
                context.stopService(Intent(context, TransferService::class.java))
            } catch (_: Exception) {
                // 忽略。
            }
        }
    }
}
