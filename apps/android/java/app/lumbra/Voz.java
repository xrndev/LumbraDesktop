package app.lumbra;

import android.app.Activity;
import android.content.ActivityNotFoundException;
import android.content.Context;
import android.content.Intent;
import android.os.Bundle;
import android.speech.RecognizerIntent;
import java.util.List;

/** Dicta una búsqueda con el reconocedor del aparato, que es quien escucha: Lumbra solo recibe el texto. */
public final class Voz extends Activity {
    static { System.loadLibrary("lumbra"); }
    private static native void oye(String texto);

    private static Intent pide() { return new Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH); }
    static boolean hay(Context c) { return pide().resolveActivity(c.getPackageManager()) != null; }

    @Override protected void onCreate(Bundle b) {
        super.onCreate(b);
        // Al girar el aparato ya se estaba escuchando.
        if (b != null) return;
        Intent i = pide().putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_WEB_SEARCH)
            .putExtra(RecognizerIntent.EXTRA_LANGUAGE, getIntent().getStringExtra("texto")).putExtra(RecognizerIntent.EXTRA_MAX_RESULTS, 1);
        try {
            startActivityForResult(i, 1);
        } catch (ActivityNotFoundException | SecurityException e) {
            android.util.Log.w("lumbra", "voz", e);
            finish();
        }
    }
    @Override protected void onActivityResult(int que, int como, Intent d) {
        List<String> v = como == RESULT_OK && d != null ? d.getStringArrayListExtra(RecognizerIntent.EXTRA_RESULTS) : null;
        if (v != null && !v.isEmpty()) oye(v.get(0));
        finish();
    }
}
