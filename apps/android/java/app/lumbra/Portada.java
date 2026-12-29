package app.lumbra;

import android.app.PendingIntent;
import android.appwidget.AppWidgetManager;
import android.appwidget.AppWidgetProvider;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.res.Resources;
import android.graphics.BitmapFactory;
import android.net.Uri;
import android.os.Bundle;
import android.view.View;
import android.widget.RemoteViews;
import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.Collections;
import java.util.List;

/** «Seguir viendo» en la pantalla de inicio. Pinta lo que la aplicación dejó escrito en la carpeta widget. */
public final class Portada extends AppWidgetProvider {
    private static final int MAX = 4;

    @Override public void onUpdate(Context c, AppWidgetManager m, int[] ids) { for (int id : ids) pinta(c, m, id); }
    @Override public void onAppWidgetOptionsChanged(Context c, AppWidgetManager m, int id, Bundle b) { pinta(c, m, id); }
    static void renueva(Context c) {
        AppWidgetManager m = AppWidgetManager.getInstance(c);
        if (m != null) for (int id : m.getAppWidgetIds(new ComponentName(c, Portada.class))) pinta(c, m, id);
    }

    /** Primera línea, el título; segunda, qué decir si no hay nada; después, una obra por línea: tanto por ciento, posición y duración en milisegundos, título y lo que recibe Abre. */
    private static void pinta(Context c, AppWidgetManager m, int id) {
        File dir = new File(c.getFilesDir(), "widget");
        List<String> v;
        try { v = Files.readAllLines(new File(dir, "lista.txt").toPath(), StandardCharsets.UTF_8); } catch (IOException e) { v = Collections.emptyList(); }
        Resources r = c.getResources();
        RemoteViews w = new RemoteViews(c.getPackageName(), de(r, "layout", "widget"));
        w.setTextViewText(de(r, "id", "titulo"), v.isEmpty() ? "Lumbra" : v.get(0));
        w.setTextViewText(de(r, "id", "vacio"), v.size() > 1 ? v.get(1) : "");
        int fijo = PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT;
        Intent abrir = c.getPackageManager().getLaunchIntentForPackage(c.getPackageName());
        if (abrir != null) w.setOnClickPendingIntent(de(r, "id", "fondo"), PendingIntent.getActivity(c, 0, abrir, fijo));
        // Cuántas caben sin deformarse, según lo ancho y alto que lo haya dejado el usuario.
        Bundle o = m.getAppWidgetOptions(id);
        int ancho = o.getInt(AppWidgetManager.OPTION_APPWIDGET_MIN_WIDTH, 250), alto = Math.max(60, o.getInt(AppWidgetManager.OPTION_APPWIDGET_MAX_HEIGHT, 150) - 45);
        int caben = Math.max(1, Math.min(MAX, Math.round((ancho - 20) / (alto / 1.5f + 8))));
        int hay = 0;
        for (int i = 0; i < MAX; i++) {
            String[] p = i + 2 < v.size() && i < caben ? v.get(i + 2).split("\t", 5) : new String[0];
            int caja = de(r, "id", "obra" + i);
            w.setViewVisibility(caja, p.length == 5 ? View.VISIBLE : i < caben ? View.INVISIBLE : View.GONE);
            if (p.length < 5) continue;
            hay++;
            w.setImageViewBitmap(de(r, "id", "foto" + i), BitmapFactory.decodeFile(new File(dir, i + ".jpg").getPath()));
            w.setContentDescription(de(r, "id", "foto" + i), p[3]);
            w.setProgressBar(de(r, "id", "avance" + i), 100, Integer.parseInt(p[0]), false);
            w.setViewVisibility(de(r, "id", "avance" + i), p[0].equals("0") ? View.GONE : View.VISIBLE);
            Intent abre = new Intent(c, Abre.class).setData(Uri.parse("lumbra-widget:" + i)).putExtra("obra", p[4]).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
            w.setOnClickPendingIntent(caja, PendingIntent.getActivity(c, i + 1, abre, fijo));
        }
        w.setViewVisibility(de(r, "id", "vacio"), hay == 0 ? View.VISIBLE : View.GONE);
        m.updateAppWidget(id, w);
    }
    // No hay clase R: se compila sin las herramientas de Gradle.
    private static int de(Resources r, String clase, String nombre) { return r.getIdentifier(nombre, clase, "app.lumbra"); }
}
