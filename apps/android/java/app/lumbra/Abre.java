package app.lumbra;

import android.app.Activity;
import android.content.Intent;
import android.os.Bundle;

/** Abre en Lumbra la obra pulsada en el widget, esté la aplicación en marcha o no. */
public final class Abre extends Activity {
    static { System.loadLibrary("lumbra"); }
    private static native void obra(String linea);

    @Override protected void onCreate(Bundle b) {
        super.onCreate(b);
        String s = getIntent().getStringExtra("obra");
        if (b == null && s != null) obra(s);
        Intent i = getPackageManager().getLaunchIntentForPackage(getPackageName());
        if (i != null) startActivity(i);
        finish();
    }
}
