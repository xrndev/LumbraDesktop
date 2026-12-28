package app.lumbra;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Intent;
import android.os.Build;
import android.os.IBinder;
import android.os.PowerManager;

/** Aviso con el progreso. Mientras existe, Android no corta la descarga, que la hace Rust. Todo va por el hilo principal. */
public final class Descargas extends Service {
    static boolean preguntado;
    private static Descargas viva;
    private static boolean pedida;
    private static String titulo = "", detalle = "";
    private static int parte;
    private PowerManager.WakeLock despierto;

    /** Devuelve falso si hay que arrancar el servicio. */
    static boolean pon(String t, String d, int p) {
        titulo = t; detalle = d; parte = p;
        if (viva != null) ((NotificationManager) viva.getSystemService(NOTIFICATION_SERVICE)).notify(1, viva.aviso());
        boolean ya = pedida;
        pedida = true;
        return ya;
    }
    static void para() {
        pedida = false;
        // Si aún está arrancando, se para sola al terminar de hacerlo.
        if (viva != null) viva.stopSelf();
    }

    private Notification aviso() {
        PendingIntent abrir = PendingIntent.getActivity(this, 0, getPackageManager().getLaunchIntentForPackage(getPackageName()), PendingIntent.FLAG_IMMUTABLE);
        return new Notification.Builder(this, "descargas").setSmallIcon(android.R.drawable.stat_sys_download).setContentTitle(titulo).setContentText(detalle)
            .setProgress(100, Math.max(0, parte), parte < 0).setOngoing(true).setOnlyAlertOnce(true).setContentIntent(abrir).build();
    }

    @Override public int onStartCommand(Intent i, int flags, int id) {
        NotificationChannel canal = new NotificationChannel("descargas", "Lumbra", NotificationManager.IMPORTANCE_LOW);
        ((NotificationManager) getSystemService(NOTIFICATION_SERVICE)).createNotificationChannel(canal);
        // 1: FOREGROUND_SERVICE_TYPE_DATA_SYNC.
        if (Build.VERSION.SDK_INT >= 29) startForeground(1, aviso(), 1); else startForeground(1, aviso());
        viva = this;
        if (despierto == null) {
            despierto = ((PowerManager) getSystemService(POWER_SERVICE)).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "lumbra:descarga");
            despierto.acquire(6 * 3600 * 1000L);
        }
        if (!pedida) stopSelf();
        return START_NOT_STICKY;
    }
    @Override public void onDestroy() {
        viva = null;
        if (despierto != null && despierto.isHeld()) despierto.release();
        super.onDestroy();
    }
    /** Android 15 da un máximo de seis horas al día: pasado ese tiempo hay que parar. */
    @Override public void onTimeout(int id, int tipo) { stopSelf(); }
    @Override public IBinder onBind(Intent i) { return null; }
}
