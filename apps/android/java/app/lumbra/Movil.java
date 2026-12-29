package app.lumbra;

import android.app.Activity;
import android.app.PendingIntent;
import android.app.PictureInPictureParams;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.pm.PackageInstaller;
import android.media.AudioManager;
import android.media.audiofx.DynamicsProcessing;
import android.os.Build;
import android.provider.Settings;
import android.util.Rational;
import android.view.Display;
import android.view.WindowManager;
import java.io.File;
import java.io.FileInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;

/** Lo que Rust pide a Android. Salvo los niveles, se llama desde el hilo principal. */
public final class Movil {
    private Movil() {}
    // Ya está cargada, pero así Java encuentra también sus funciones.
    static { System.loadLibrary("lumbra"); }
    /** Una orden de fuera de la aplicación; los números son los de Mando. */
    static native void orden(int que, long valor);

    /** giro: constante SCREEN_ORIENTATION. video: esconde las barras del sistema. */
    public static void pantalla(Activity a, int giro, boolean video) {
        a.setRequestedOrientation(giro);
        // LAYOUT_STABLE | LAYOUT_HIDE_NAVIGATION | LAYOUT_FULLSCREEN, y para el vídeo HIDE_NAVIGATION | FULLSCREEN | IMMERSIVE_STICKY.
        a.getWindow().getDecorView().setSystemUiVisibility(0x700 | (video ? 0x1006 : 0));
        if (!video) {
            WindowManager.LayoutParams p = a.getWindow().getAttributes();
            p.screenBrightness = WindowManager.LayoutParams.BRIGHTNESS_OVERRIDE_NONE;
            a.getWindow().setAttributes(p);
        }
    }

    public static void ventana(Activity a, boolean sola, boolean ya, int ancho, int alto) {
        if (Build.VERSION.SDK_INT < 26 || !a.getPackageManager().hasSystemFeature("android.software.picture_in_picture")) return;
        PictureInPictureParams.Builder b = new PictureInPictureParams.Builder();
        // Android solo admite proporciones entre 1:2,39 y 2,39:1.
        double k = Math.max(0.42, Math.min(2.38, alto > 0 ? (double) ancho / alto : 16.0 / 9));
        b.setAspectRatio(new Rational((int) (k * 1000), 1000));
        // Que aparezca sola al salir existe desde Android 12.
        if (Build.VERSION.SDK_INT >= 31) b.setAutoEnterEnabled(sola);
        try {
            if (ya) a.enterPictureInPictureMode(b.build()); else a.setPictureInPictureParams(b.build());
        } catch (IllegalStateException e) {
            android.util.Log.w("lumbra", "ventana flotante", e);
        }
    }

    public static float volumen(Context c) {
        AudioManager m = (AudioManager) c.getSystemService(Context.AUDIO_SERVICE);
        return (float) m.getStreamVolume(AudioManager.STREAM_MUSIC) / m.getStreamMaxVolume(AudioManager.STREAM_MUSIC);
    }
    public static void ponVolumen(Context c, float v) {
        AudioManager m = (AudioManager) c.getSystemService(Context.AUDIO_SERVICE);
        int n = Math.round(v * m.getStreamMaxVolume(AudioManager.STREAM_MUSIC));
        if (n != m.getStreamVolume(AudioManager.STREAM_MUSIC)) m.setStreamVolume(AudioManager.STREAM_MUSIC, n, 0);
    }
    /** Número con el que el reproductor abre el sonido, para poder ponerle efectos. */
    public static int sesion(Context c) { return ((AudioManager) c.getSystemService(Context.AUDIO_SERVICE)).generateAudioSessionId(); }
    private static DynamicsProcessing noche;
    /** Modo noche: junta lo flojo con lo fuerte, realza la voz y pone un techo. */
    public static void noche(int sesion, boolean si) {
        if (Build.VERSION.SDK_INT < 28) return;
        if (noche != null) { noche.release(); noche = null; }
        if (!si) return;
        try {
            DynamicsProcessing.Config k = new DynamicsProcessing.Config.Builder(DynamicsProcessing.VARIANT_FAVOR_FREQUENCY_RESOLUTION, 2, false, 0, true, 3, false, 0, true).build();
            DynamicsProcessing.Mbc m = new DynamicsProcessing.Mbc(true, true, 3);
            // Hasta qué frecuencia, ataque, caída, proporción, umbral, codo, silencio, expansión, y ganancia antes y después.
            m.setBand(0, new DynamicsProcessing.MbcBand(true, 200, 10, 300, 6, -34, 6, -90, 1, 0, 4));
            m.setBand(1, new DynamicsProcessing.MbcBand(true, 4500, 10, 300, 4, -34, 6, -90, 1, 0, 13));
            m.setBand(2, new DynamicsProcessing.MbcBand(true, 20000, 10, 300, 4, -34, 6, -90, 1, 0, 8));
            k.setMbcAllChannelsTo(m);
            k.setLimiterAllChannelsTo(new DynamicsProcessing.Limiter(true, true, 0, 1, 80, 10, -5, 0));
            noche = new DynamicsProcessing(0, sesion, k);
            noche.setEnabled(true);
        } catch (RuntimeException e) {
            android.util.Log.w("lumbra", "modo noche", e);
        }
    }
    public static void widget(Activity a) { Portada.renueva(a); Siguiente.renueva(a); }
    /** El que le ha puesto el usuario o, si no, el modelo. */
    public static String nombre(Context c) {
        String s = Settings.Global.getString(c.getContentResolver(), "device_name");
        return s == null || s.trim().isEmpty() ? Build.MODEL : s;
    }
    public static void elige(Activity a) { a.startActivity(new Intent(a, Elige.class)); }

    /** Lo que se desvía cada fotograma; cero si caben un número justo de veces. */
    private static double desvio(double hz, double fps) { double n = hz / fps; return n < 0.9 ? 1 : Math.abs(n - Math.round(n)) / Math.round(n); }
    /** Pone la pantalla a un refresco que vaya con el vídeo, sin cambiar de resolución. Cero: el de siempre. */
    public static void fotogramas(Activity a, float fps) {
        Display d = a.getWindowManager().getDefaultDisplay();
        WindowManager.LayoutParams p = a.getWindow().getAttributes();
        int id = 0;
        if (fps >= 20 && fps <= 61) {
            Display.Mode ya = d.getMode(), mejor = null;
            for (double tope : new double[] {0.0004, 0.0015}) {
                if (desvio(ya.getRefreshRate(), fps) < tope) { mejor = ya; break; }
                for (Display.Mode m : d.getSupportedModes()) {
                    if (m.getPhysicalWidth() != ya.getPhysicalWidth() || m.getPhysicalHeight() != ya.getPhysicalHeight() || desvio(m.getRefreshRate(), fps) >= tope) continue;
                    if (mejor == null || m.getRefreshRate() > mejor.getRefreshRate()) mejor = m;
                }
                if (mejor != null) break;
            }
            if (mejor == null || (mejor == ya && p.preferredDisplayModeId == 0)) return;
            id = mejor.getModeId();
        }
        if (p.preferredDisplayModeId == id) return;
        p.preferredDisplayModeId = id;
        a.getWindow().setAttributes(p);
        android.util.Log.i("lumbra", "modo de pantalla " + id + " para " + fps);
    }
    public static float brillo(Activity a) {
        float b = a.getWindow().getAttributes().screenBrightness;
        return b >= 0 ? b : Settings.System.getInt(a.getContentResolver(), Settings.System.SCREEN_BRIGHTNESS, 128) / 255f;
    }
    public static void ponBrillo(Activity a, float v) {
        WindowManager.LayoutParams p = a.getWindow().getAttributes();
        p.screenBrightness = Math.max(0.01f, v);
        a.getWindow().setAttributes(p);
    }

    /** Arranca la cola; la primera vez pide permiso para el aviso. */
    public static void descarga(Activity a) {
        permiso(a);
        try {
            a.startForegroundService(new Intent(a, Descargas.class));
        } catch (RuntimeException e) {
            // Con la aplicación por detrás no siempre deja: la cola sigue al volver a abrirla.
            android.util.Log.w("lumbra", "descargas", e);
        }
    }
    private static boolean preguntado;
    private static void permiso(Activity a) {
        if (Build.VERSION.SDK_INT < 33 || preguntado) return;
        preguntado = true;
        if (a.checkSelfPermission("android.permission.POST_NOTIFICATIONS") != 0) a.requestPermissions(new String[] {"android.permission.POST_NOTIFICATIONS"}, 1);
    }
    /** Avisos de episodios nuevos con la aplicación cerrada. pregunta: el usuario acaba de pedirlos. */
    public static void avisos(Activity a, boolean si, boolean pregunta) {
        if (si && pregunta) permiso(a);
        Avisos.programa(a, si);
    }

    /** Abre la cámara para leer el código de otro dispositivo. */
    public static void escanea(Activity a, String texto) { a.startActivity(new Intent(a, Escaner.class).putExtra("texto", texto)); }
    public static boolean dicta(Context c) { return Voz.hay(c); }
    /** Escucha una búsqueda. idioma: como es-ES. */
    public static void escucha(Activity a, String idioma) { a.startActivity(new Intent(a, Voz.class).putExtra("texto", idioma)); }
    public static void comparte(Activity a, String texto) {
        a.startActivity(Intent.createChooser(new Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, texto), null));
    }

    /** titulo nulo: ya no se ve nada. */
    public static void reproduce(Activity a, String titulo, boolean pausa, long ms, long total, float velocidad, boolean siguiente) {
        if (titulo == null) Mando.quita(a); else Mando.pon(a, titulo, pausa, ms, total, velocidad, siguiente);
    }

    /** Instala una versión descargada, con el permiso y la confirmación de Android, que comprueba que la firma es la misma. */
    public static void instala(Activity a, String apk) {
        final Context c = a.getApplicationContext();
        final String accion = "app.lumbra.INSTALA";
        BroadcastReceiver r = new BroadcastReceiver() {
            @Override public void onReceive(Context x, Intent i) {
                int estado = i.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE);
                if (estado == PackageInstaller.STATUS_PENDING_USER_ACTION) { a.startActivity(((Intent) i.getParcelableExtra(Intent.EXTRA_INTENT))); return; }
                c.unregisterReceiver(this);
                if (estado != PackageInstaller.STATUS_SUCCESS) android.util.Log.w("lumbra", "instalar: " + i.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE));
            }
        };
        if (Build.VERSION.SDK_INT >= 33) c.registerReceiver(r, new IntentFilter(accion), 4); else c.registerReceiver(r, new IntentFilter(accion));
        new Thread(() -> {
            PackageInstaller p = c.getPackageManager().getPackageInstaller();
            try {
                PackageInstaller.SessionParams k = new PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL);
                k.setAppPackageName(c.getPackageName());
                try (PackageInstaller.Session s = p.openSession(p.createSession(k))) {
                    File f = new File(apk);
                    try (InputStream de = new FileInputStream(f); OutputStream en = s.openWrite("lumbra", 0, f.length())) {
                        byte[] b = new byte[1 << 16];
                        for (int n; (n = de.read(b)) > 0; ) en.write(b, 0, n);
                        s.fsync(en);
                    }
                    // Android rellena el resultado, así que tiene que ser modificable.
                    int modo = Build.VERSION.SDK_INT >= 31 ? PendingIntent.FLAG_MUTABLE : 0;
                    s.commit(PendingIntent.getBroadcast(c, 0, new Intent(accion).setPackage(c.getPackageName()), modo | PendingIntent.FLAG_UPDATE_CURRENT).getIntentSender());
                }
            } catch (IOException | RuntimeException e) {
                android.util.Log.w("lumbra", "instalar", e);
            }
        }, "instalar").start();
    }
}
