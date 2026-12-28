package app.lumbra;

import android.app.Activity;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.graphics.drawable.Icon;
import android.media.AudioAttributes;
import android.media.AudioFocusRequest;
import android.media.AudioManager;
import android.media.MediaMetadata;
import android.media.session.MediaSession;
import android.media.session.PlaybackState;
import android.os.Build;
import android.os.Bundle;

/** Controles fuera de Lumbra: auriculares, ventana flotante, aviso y pantalla de bloqueo. Se llama desde el hilo principal. */
final class Mando {
    private Mando() {}
    // Las mismas que en `orden` de apps/android/src/lib.rs.
    private static final int SEGUIR = 1, PAUSAR = 2, SIGUIENTE = 3, ADELANTE = 4, ATRAS = 5, IR = 6;
    private static final String ORDEN = "app.lumbra.ORDEN";
    private static MediaSession sesion;
    private static AudioFocusRequest foco;
    private static boolean conFoco;

    private static final BroadcastReceiver ORDENES = new BroadcastReceiver() {
        // Al desenchufar los auriculares se pausa, para que no suene por el altavoz.
        @Override public void onReceive(Context c, Intent i) { Movil.orden(ORDEN.equals(i.getAction()) ? i.getIntExtra("que", PAUSAR) : PAUSAR, 0); }
    };

    private static void abre(Activity a) {
        Context c = a.getApplicationContext();
        sesion = new MediaSession(c, "Lumbra");
        sesion.setCallback(new MediaSession.Callback() {
            @Override public void onPlay() { Movil.orden(SEGUIR, 0); }
            @Override public void onPause() { Movil.orden(PAUSAR, 0); }
            @Override public void onStop() { Movil.orden(PAUSAR, 0); }
            @Override public void onSkipToNext() { Movil.orden(SIGUIENTE, 0); }
            @Override public void onSkipToPrevious() { Movil.orden(ATRAS, 0); }
            @Override public void onFastForward() { Movil.orden(ADELANTE, 0); }
            @Override public void onRewind() { Movil.orden(ATRAS, 0); }
            @Override public void onCustomAction(String que, Bundle b) { Movil.orden("atras".equals(que) ? ATRAS : ADELANTE, 0); }
            @Override public void onSeekTo(long ms) { Movil.orden(IR, ms); }
        });
        sesion.setActive(true);
        IntentFilter f = new IntentFilter(ORDEN);
        f.addAction(AudioManager.ACTION_AUDIO_BECOMING_NOISY);
        // 4: RECEIVER_NOT_EXPORTED.
        if (Build.VERSION.SDK_INT >= 33) c.registerReceiver(ORDENES, f, 4); else c.registerReceiver(ORDENES, f);
    }

    static void pon(Activity a, String titulo, boolean pausa, long ms, long total, float velocidad, boolean siguiente) {
        if (sesion == null) abre(a);
        AudioManager audio = (AudioManager) a.getSystemService(Context.AUDIO_SERVICE);
        if (!pausa && !conFoco) {
            // Una llamada u otra aplicación que empieza a sonar pausa el vídeo.
            foco = new AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN).setAudioAttributes(new AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA).setContentType(AudioAttributes.CONTENT_TYPE_MOVIE).build())
                .setOnAudioFocusChangeListener(k -> { if (k == AudioManager.AUDIOFOCUS_LOSS || k == AudioManager.AUDIOFOCUS_LOSS_TRANSIENT) { conFoco = false; Movil.orden(PAUSAR, 0); } }).build();
            conFoco = audio.requestAudioFocus(foco) == AudioManager.AUDIOFOCUS_REQUEST_GRANTED;
        }
        long puede = PlaybackState.ACTION_PLAY | PlaybackState.ACTION_PAUSE | PlaybackState.ACTION_PLAY_PAUSE | PlaybackState.ACTION_FAST_FORWARD | PlaybackState.ACTION_REWIND | PlaybackState.ACTION_SEEK_TO;
        if (siguiente) puede |= PlaybackState.ACTION_SKIP_TO_NEXT;
        sesion.setPlaybackState(new PlaybackState.Builder().setActions(puede)
            // Desde Android 13 el panel del sistema solo enseña estos.
            .addCustomAction("atras", "-10 s", android.R.drawable.ic_media_rew).addCustomAction("adelante", "+10 s", android.R.drawable.ic_media_ff)
            .setState(pausa ? PlaybackState.STATE_PAUSED : PlaybackState.STATE_PLAYING, ms, velocidad).build());
        sesion.setMetadata(new MediaMetadata.Builder().putString(MediaMetadata.METADATA_KEY_TITLE, titulo).putString(MediaMetadata.METADATA_KEY_ARTIST, "Lumbra").putLong(MediaMetadata.METADATA_KEY_DURATION, total).build());

        NotificationManager m = (NotificationManager) a.getSystemService(Context.NOTIFICATION_SERVICE);
        m.createNotificationChannel(new NotificationChannel("video", "Lumbra", NotificationManager.IMPORTANCE_LOW));
        Notification.Builder b = new Notification.Builder(a, "video").setSmallIcon(android.R.drawable.ic_media_play).setContentTitle(titulo).setOngoing(!pausa).setShowWhen(false).setVisibility(Notification.VISIBILITY_PUBLIC)
            .setContentIntent(PendingIntent.getActivity(a, 0, a.getPackageManager().getLaunchIntentForPackage(a.getPackageName()), PendingIntent.FLAG_IMMUTABLE))
            .addAction(boton(a, android.R.drawable.ic_media_rew, "-10 s", ATRAS))
            .addAction(boton(a, pausa ? android.R.drawable.ic_media_play : android.R.drawable.ic_media_pause, pausa ? "▶" : "❚❚", pausa ? SEGUIR : PAUSAR))
            .addAction(boton(a, android.R.drawable.ic_media_ff, "+10 s", ADELANTE));
        if (siguiente) b.addAction(boton(a, android.R.drawable.ic_media_next, "»", SIGUIENTE));
        m.notify(3, b.setStyle(new Notification.MediaStyle().setMediaSession(sesion.getSessionToken()).setShowActionsInCompactView(0, 1, 2)).build());
    }
    private static Notification.Action boton(Context c, int icono, String texto, int que) {
        PendingIntent p = PendingIntent.getBroadcast(c, que, new Intent(ORDEN).setPackage(c.getPackageName()).putExtra("que", que), PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
        return new Notification.Action.Builder(Icon.createWithResource(c, icono), texto, p).build();
    }
    static void quita(Activity a) {
        ((NotificationManager) a.getSystemService(Context.NOTIFICATION_SERVICE)).cancel(3);
        if (conFoco) ((AudioManager) a.getSystemService(Context.AUDIO_SERVICE)).abandonAudioFocusRequest(foco);
        conFoco = false;
        if (sesion == null) return;
        a.getApplicationContext().unregisterReceiver(ORDENES);
        sesion.release();
        sesion = null;
    }
}
