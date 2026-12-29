package app.lumbra;

import android.app.Activity;
import android.content.ActivityNotFoundException;
import android.content.Intent;
import android.database.Cursor;
import android.net.Uri;
import android.os.Bundle;
import android.provider.OpenableColumns;
import java.io.File;
import java.io.IOException;
import java.io.InputStream;
import java.nio.file.Files;
import java.nio.file.StandardCopyOption;

/** Deja elegir un fichero y entrega a Rust una copia, que él borra al leerla. */
public final class Elige extends Activity {
    static { System.loadLibrary("lumbra"); }
    /** Vacío: no ha podido ser. */
    private static native void elegido(String ruta);

    @Override protected void onCreate(Bundle b) {
        super.onCreate(b);
        // Al girar el aparato ya se estaba eligiendo.
        if (b != null) return;
        try {
            startActivityForResult(new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*"), 1);
        } catch (ActivityNotFoundException e) {
            android.util.Log.w("lumbra", "ficheros", e);
            elegido("");
            finish();
        }
    }
    @Override protected void onActivityResult(int que, int como, Intent d) {
        Uri u = como == RESULT_OK && d != null ? d.getData() : null;
        if (u != null) new Thread(() -> elegido(copia(u)), "elige").start();
        finish();
    }
    private String copia(Uri u) {
        String n = "datos.csv";
        try (Cursor c = getContentResolver().query(u, new String[] {OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (c != null && c.moveToFirst() && c.getString(0) != null) n = new File(c.getString(0)).getName();
        } catch (RuntimeException e) { android.util.Log.w("lumbra", "nombre", e); }
        File dir = new File(getCacheDir(), "importa"), f = new File(dir, n);
        dir.mkdirs();
        try (InputStream i = getContentResolver().openInputStream(u)) {
            if (i == null) return "";
            Files.copy(i, f.toPath(), StandardCopyOption.REPLACE_EXISTING);
            return f.getPath();
        } catch (IOException | RuntimeException e) {
            android.util.Log.w("lumbra", "copia", e);
            return "";
        }
    }
}
