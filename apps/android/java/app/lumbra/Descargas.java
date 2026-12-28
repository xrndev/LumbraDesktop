package app.lumbra;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Intent;
import android.net.ConnectivityManager;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.os.Build;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.os.PowerManager;

/** Lleva la cola de descargas en un proceso propio: sigue aunque se cierre Lumbra. El trabajo lo hace Rust. */
public final class Descargas extends Service {
    static { System.loadLibrary("lumbra"); }
    private static Descargas viva;
    private final Handler principal = new Handler(Looper.getMainLooper());
    private PowerManager.WakeLock despierto;
    private ConnectivityManager.NetworkCallback red;
    private boolean trabajando;
    private int ultimo;

    /** Descarga hasta vaciar la cola. dir: carpeta de datos. */
    private static native void trabaja(String dir);
    private static native void wifi(boolean si);

    /** Desde Rust. parte: tanto por ciento, -1 si no se sabe, 100 al terminar y -2 si ha fallado. */
    static void avisa(String titulo, String detalle, int parte) {
        Descargas d = viva;
        if (d == null) return;
        NotificationManager m = d.avisos();
        if (parte == 100 || parte == -2) m.notify(titulo.hashCode() | 1 << 30, d.aviso(titulo, detalle, parte)); else m.notify(1, d.aviso(titulo, detalle, parte));
    }
    private NotificationManager avisos() { return (NotificationManager) getSystemService(NOTIFICATION_SERVICE); }
    private Notification aviso(String titulo, String detalle, int parte) {
        PendingIntent abrir = PendingIntent.getActivity(this, 0, getPackageManager().getLaunchIntentForPackage(getPackageName()), PendingIntent.FLAG_IMMUTABLE);
        boolean fin = parte == 100 || parte == -2;
        Notification.Builder b = new Notification.Builder(this, "descargas").setContentTitle(titulo).setContentText(detalle).setContentIntent(abrir).setOnlyAlertOnce(true)
            .setSmallIcon(parte == 100 ? android.R.drawable.stat_sys_download_done : parte == -2 ? android.R.drawable.stat_notify_error : android.R.drawable.stat_sys_download);
        if (fin) b.setAutoCancel(true); else b.setOngoing(true).setProgress(100, Math.max(0, parte), parte < 0);
        return b.build();
    }

    @Override public int onStartCommand(Intent i, int flags, int id) {
        viva = this;
        ultimo = id;
        avisos().createNotificationChannel(new NotificationChannel("descargas", "Lumbra", NotificationManager.IMPORTANCE_LOW));
        try {
            // 1: FOREGROUND_SERVICE_TYPE_DATA_SYNC.
            if (Build.VERSION.SDK_INT >= 29) startForeground(1, aviso("Lumbra", "", -1), 1); else startForeground(1, aviso("Lumbra", "", -1));
        } catch (RuntimeException e) {
            // Si Android lo reabre por su cuenta puede no dejar: la cola sigue al abrir Lumbra.
            android.util.Log.w("lumbra", "servicio de descargas", e);
            stopSelf();
            return START_NOT_STICKY;
        }
        if (despierto == null) {
            despierto = ((PowerManager) getSystemService(POWER_SERVICE)).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "lumbra:descarga");
            despierto.acquire(6 * 3600 * 1000L);
            mira();
        }
        empieza();
        return START_STICKY;
    }
    private void empieza() {
        if (trabajando) return;
        trabajando = true;
        final int id = ultimo;
        new Thread(() -> {
            trabaja(getFilesDir().getAbsolutePath());
            principal.post(() -> { trabajando = false; if (id != ultimo) empieza(); else stopSelf(); });
        }, "descargas").start();
    }
    /** Sigue si la red es de pago por datos o no. */
    private void mira() {
        ConnectivityManager c = (ConnectivityManager) getSystemService(CONNECTIVITY_SERVICE);
        wifi(!c.isActiveNetworkMetered());
        red = new ConnectivityManager.NetworkCallback() {
            @Override public void onCapabilitiesChanged(Network n, NetworkCapabilities k) { wifi(k.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED)); }
            @Override public void onLost(Network n) { wifi(false); }
        };
        c.registerDefaultNetworkCallback(red);
    }
    @Override public void onDestroy() {
        viva = null;
        if (red != null) ((ConnectivityManager) getSystemService(CONNECTIVITY_SERVICE)).unregisterNetworkCallback(red);
        if (despierto != null && despierto.isHeld()) despierto.release();
        super.onDestroy();
        // El hilo de Rust no debe seguir sin servicio. Este proceso no hace nada más.
        System.exit(0);
    }
    /** Android 15 da un máximo de seis horas al día: pasado ese tiempo hay que parar. */
    @Override public void onTimeout(int id, int tipo) { stopSelf(); }
    @Override public IBinder onBind(Intent i) { return null; }
}
