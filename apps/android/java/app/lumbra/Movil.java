package app.lumbra;

import android.app.Activity;
import android.app.PictureInPictureParams;
import android.content.Context;
import android.content.Intent;
import android.media.AudioManager;
import android.os.Build;
import android.provider.Settings;
import android.util.Rational;
import android.view.WindowManager;

/** Lo que Rust pide a Android. Salvo los niveles, se llama desde el hilo principal. */
public final class Movil {
    private Movil() {}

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
    public static float brillo(Activity a) {
        float b = a.getWindow().getAttributes().screenBrightness;
        return b >= 0 ? b : Settings.System.getInt(a.getContentResolver(), Settings.System.SCREEN_BRIGHTNESS, 128) / 255f;
    }
    public static void ponBrillo(Activity a, float v) {
        WindowManager.LayoutParams p = a.getWindow().getAttributes();
        p.screenBrightness = Math.max(0.01f, v);
        a.getWindow().setAttributes(p);
    }

    /** titulo nulo: ya no hay ninguna descarga. */
    public static void descarga(Activity a, String titulo, String detalle, int parte) {
        if (titulo == null) { Descargas.para(); return; }
        if (Descargas.pon(titulo, detalle, parte)) return;
        if (Build.VERSION.SDK_INT >= 33 && !Descargas.preguntado) {
            Descargas.preguntado = true;
            if (a.checkSelfPermission("android.permission.POST_NOTIFICATIONS") != 0) a.requestPermissions(new String[] {"android.permission.POST_NOTIFICATIONS"}, 1);
        }
        try {
            a.startForegroundService(new Intent(a, Descargas.class));
        } catch (RuntimeException e) {
            // Con la aplicación por detrás no siempre deja: la descarga sigue igual, sin aviso.
            Descargas.para();
            android.util.Log.w("lumbra", "aviso de descarga", e);
        }
    }
}
