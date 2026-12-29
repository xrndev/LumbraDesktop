package app.lumbra;

import android.app.Activity;
import android.content.Intent;
import android.os.Bundle;
import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;

/** Abre en Lumbra la obra pulsada en el widget o en la portada de la tele, esté la aplicación en marcha o no. */
public final class Abre extends Activity {
    static { System.loadLibrary("lumbra"); }
    private static native void obra(String linea);

    private boolean puesta(String s) {
        try {
            for (String l : Files.readAllLines(new File(getFilesDir(), "widget/lista.txt").toPath(), StandardCharsets.UTF_8)) if (l.endsWith("\t" + s)) return true;
        } catch (IOException e) { android.util.Log.w("lumbra", "abrir", e); }
        return false;
    }
    @Override protected void onCreate(Bundle b) {
        super.onCreate(b);
        String s = getIntent().getStringExtra("obra");
        // Cualquier aplicación puede llamar aquí: solo vale lo que Lumbra tiene puesto fuera.
        if (b == null && s != null && puesta(s)) obra(s);
        Intent i = getPackageManager().getLaunchIntentForPackage(getPackageName());
        if (i != null) startActivity(i);
        finish();
    }
}
