package app.lumbra;

import android.content.ContentResolver;
import android.content.ContentValues;
import android.content.Context;
import android.content.Intent;
import android.database.Cursor;
import android.media.tv.TvContract;
import android.media.tv.TvContract.WatchNextPrograms;
import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.Collections;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

/** «Seguir viendo» en la portada de Android TV y Google TV, con lo mismo que el widget. Fire TV no lo ofrece. */
final class Siguiente {
    private Siguiente() {}
    static void renueva(Context a) {
        Context c = a.getApplicationContext();
        if (!c.getPackageManager().hasSystemFeature("android.software.leanback")) return;
        new Thread(() -> {
            try { pon(c); } catch (RuntimeException e) { android.util.Log.w("lumbra", "portada de la tele", e); }
        }, "portada").start();
    }
    private static synchronized void pon(Context c) {
        List<String> v;
        try { v = Files.readAllLines(new File(c.getFilesDir(), "widget/lista.txt").toPath(), StandardCharsets.UTF_8); } catch (IOException e) { v = Collections.emptyList(); }
        ContentResolver r = c.getContentResolver();
        Map<String, Long> puestas = new HashMap<>();
        Map<String, Long> quitadas = new HashMap<>();
        String[] columnas = {WatchNextPrograms._ID, WatchNextPrograms.COLUMN_INTERNAL_PROVIDER_ID, WatchNextPrograms.COLUMN_BROWSABLE, WatchNextPrograms.COLUMN_LAST_PLAYBACK_POSITION_MILLIS};
        try (Cursor q = r.query(WatchNextPrograms.CONTENT_URI, columnas, null, null, null)) {
            while (q != null && q.moveToNext()) {
                puestas.put(q.getString(1), q.getLong(0));
                // Quitada por el usuario: no vuelve mientras no la siga viendo.
                if (q.getInt(2) == 0) quitadas.put(q.getString(1), q.getLong(3));
            }
        }
        long ahora = System.currentTimeMillis();
        for (int i = 2; i < v.size(); i++) {
            String[] p = v.get(i).split("\t", 5), o = p.length == 5 ? p[4].split("\t", 5) : new String[0];
            if (o.length < 5) continue;
            Long hay = puestas.remove(o[1]), antes = quitadas.get(o[1]);
            long va = Long.parseLong(p[1]), dura = Long.parseLong(p[2]);
            if (antes != null && antes == va) continue;
            ContentValues w = new ContentValues();
            w.put(WatchNextPrograms.COLUMN_INTERNAL_PROVIDER_ID, o[1]);
            w.put(WatchNextPrograms.COLUMN_TYPE, o[2].equals("movie") ? WatchNextPrograms.TYPE_MOVIE : WatchNextPrograms.TYPE_TV_SERIES);
            w.put(WatchNextPrograms.COLUMN_WATCH_NEXT_TYPE, va > 0 ? WatchNextPrograms.WATCH_NEXT_TYPE_CONTINUE : WatchNextPrograms.WATCH_NEXT_TYPE_NEXT);
            w.put(WatchNextPrograms.COLUMN_TITLE, p[3]);
            w.put(WatchNextPrograms.COLUMN_LAST_PLAYBACK_POSITION_MILLIS, va);
            w.put(WatchNextPrograms.COLUMN_DURATION_MILLIS, dura);
            w.put(WatchNextPrograms.COLUMN_LAST_ENGAGEMENT_TIME_UTC_MILLIS, ahora - i * 1000L);
            w.put(WatchNextPrograms.COLUMN_POSTER_ART_ASPECT_RATIO, WatchNextPrograms.ASPECT_RATIO_2_3);
            if (!o[3].isEmpty()) w.put(WatchNextPrograms.COLUMN_POSTER_ART_URI, o[3]);
            w.put(WatchNextPrograms.COLUMN_INTENT_URI, new Intent(c, Abre.class).putExtra("obra", p[4]).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK).toUri(Intent.URI_INTENT_SCHEME));
            if (hay != null && antes == null) { r.update(TvContract.buildWatchNextProgramUri(hay), w, null, null); continue; }
            if (hay != null) r.delete(TvContract.buildWatchNextProgramUri(hay), null, null);
            r.insert(WatchNextPrograms.CONTENT_URI, w);
        }
        // Lo que ya no se está viendo.
        for (long id : puestas.values()) r.delete(TvContract.buildWatchNextProgramUri(id), null, null);
    }
}
