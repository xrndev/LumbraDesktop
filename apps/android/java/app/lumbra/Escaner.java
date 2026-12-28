package app.lumbra;

import android.app.Activity;
import android.content.Context;
import android.content.pm.PackageManager;
import android.graphics.Color;
import android.graphics.ImageFormat;
import android.hardware.camera2.CameraAccessException;
import android.hardware.camera2.CameraCaptureSession;
import android.hardware.camera2.CameraCharacteristics;
import android.hardware.camera2.CameraDevice;
import android.hardware.camera2.CameraManager;
import android.hardware.camera2.CaptureRequest;
import android.hardware.camera2.params.StreamConfigurationMap;
import android.media.Image;
import android.media.ImageReader;
import android.os.Bundle;
import android.os.Handler;
import android.os.HandlerThread;
import android.util.Log;
import android.util.Size;
import android.view.Gravity;
import android.view.SurfaceHolder;
import android.view.SurfaceView;
import android.widget.FrameLayout;
import android.widget.TextView;
import java.nio.ByteBuffer;
import java.util.Arrays;

/** Lee con la cámara el código de otro dispositivo. Las imágenes no se guardan ni salen de aquí. */
public final class Escaner extends Activity implements SurfaceHolder.Callback {
    static { System.loadLibrary("lumbra"); }
    /** Verdadero si en la imagen, en grises, hay un código de Lumbra; Rust ya se queda con él. */
    private static native boolean lee(byte[] gris, int ancho, int alto, int paso);

    private SurfaceView vista;
    private CameraDevice camara;
    private ImageReader lector;
    private HandlerThread hilo;
    private Handler mano;
    private Size medida;
    private String cual;
    private boolean lista, abriendo;

    @Override protected void onCreate(Bundle b) {
        super.onCreate(b);
        FrameLayout f = new FrameLayout(this);
        f.setBackgroundColor(Color.BLACK);
        vista = new SurfaceView(this);
        TextView t = new TextView(this);
        t.setText(getIntent().getStringExtra("texto"));
        t.setTextColor(Color.WHITE);
        t.setTextSize(18);
        t.setGravity(Gravity.CENTER);
        int m = (int) (24 * getResources().getDisplayMetrics().density);
        t.setPadding(m, 3 * m, m, m);
        if (!elige()) { finish(); return; }
        // El sensor está tumbado: en vertical, el lado largo queda de arriba abajo.
        int w = getResources().getDisplayMetrics().widthPixels;
        f.addView(vista, new FrameLayout.LayoutParams(w, w * medida.getWidth() / medida.getHeight(), Gravity.CENTER));
        f.addView(t, new FrameLayout.LayoutParams(-1, -2, Gravity.TOP));
        setContentView(f);
        vista.getHolder().setFixedSize(medida.getWidth(), medida.getHeight());
        vista.getHolder().addCallback(this);
        if (checkSelfPermission("android.permission.CAMERA") != PackageManager.PERMISSION_GRANTED) requestPermissions(new String[] {"android.permission.CAMERA"}, 1);
    }
    /** La cámara de atrás, o la que haya, con una imagen de tamaño medio. */
    private boolean elige() {
        CameraManager c = (CameraManager) getSystemService(Context.CAMERA_SERVICE);
        try {
            for (String id : c.getCameraIdList()) {
                CameraCharacteristics k = c.getCameraCharacteristics(id);
                StreamConfigurationMap mapa = k.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP);
                Integer lado = k.get(CameraCharacteristics.LENS_FACING);
                boolean atras = lado != null && lado == CameraCharacteristics.LENS_FACING_BACK;
                if (mapa == null || (cual != null && !atras)) continue;
                Size mejor = null;
                for (Size s : mapa.getOutputSizes(ImageFormat.YUV_420_888)) {
                    if (s.getWidth() <= 1280 && s.getHeight() <= 960 && (mejor == null || s.getWidth() * s.getHeight() > mejor.getWidth() * mejor.getHeight())) mejor = s;
                }
                if (mejor == null) continue;
                cual = id;
                medida = mejor;
                if (atras) break;
            }
        } catch (CameraAccessException | RuntimeException e) {
            Log.w("lumbra", "cámara", e);
        }
        return cual != null;
    }
    @Override public void onRequestPermissionsResult(int n, String[] p, int[] r) {
        if (r.length > 0 && r[0] == PackageManager.PERMISSION_GRANTED) abre(); else finish();
    }
    @Override public void surfaceCreated(SurfaceHolder h) {}
    @Override public void surfaceChanged(SurfaceHolder h, int f, int w, int a) { lista = true; abre(); }
    @Override public void surfaceDestroyed(SurfaceHolder h) { lista = false; cierra(); }
    @Override protected void onDestroy() { cierra(); super.onDestroy(); }

    private void abre() {
        if (!lista || abriendo || isFinishing() || checkSelfPermission("android.permission.CAMERA") != PackageManager.PERMISSION_GRANTED) return;
        abriendo = true;
        hilo = new HandlerThread("camara");
        hilo.start();
        mano = new Handler(hilo.getLooper());
        lector = ImageReader.newInstance(medida.getWidth(), medida.getHeight(), ImageFormat.YUV_420_888, 2);
        lector.setOnImageAvailableListener(this::mira, mano);
        try {
            ((CameraManager) getSystemService(Context.CAMERA_SERVICE)).openCamera(cual, new CameraDevice.StateCallback() {
                @Override public void onOpened(CameraDevice c) { camara = c; empieza(c); }
                @Override public void onDisconnected(CameraDevice c) { c.close(); }
                @Override public void onError(CameraDevice c, int e) { Log.w("lumbra", "cámara: " + e); c.close(); runOnUiThread(Escaner.this::finish); }
            }, mano);
        } catch (CameraAccessException | RuntimeException e) {
            Log.w("lumbra", "cámara", e);
            finish();
        }
    }
    private void empieza(CameraDevice c) {
        try {
            CaptureRequest.Builder p = c.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW);
            p.addTarget(vista.getHolder().getSurface());
            p.addTarget(lector.getSurface());
            p.set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_PICTURE);
            c.createCaptureSession(Arrays.asList(vista.getHolder().getSurface(), lector.getSurface()), new CameraCaptureSession.StateCallback() {
                @Override public void onConfigured(CameraCaptureSession s) {
                    try { s.setRepeatingRequest(p.build(), null, mano); } catch (CameraAccessException | RuntimeException e) { Log.w("lumbra", "cámara", e); }
                }
                @Override public void onConfigureFailed(CameraCaptureSession s) { runOnUiThread(Escaner.this::finish); }
            }, mano);
        } catch (CameraAccessException | RuntimeException e) {
            // Se ha cerrado mientras se abría.
            Log.w("lumbra", "cámara", e);
        }
    }
    private void mira(ImageReader r) {
        try (Image i = r.acquireLatestImage()) {
            if (i == null || isFinishing()) return;
            Image.Plane y = i.getPlanes()[0];
            ByteBuffer b = y.getBuffer();
            byte[] gris = new byte[b.remaining()];
            b.get(gris);
            if (lee(gris, i.getWidth(), i.getHeight(), y.getRowStride())) runOnUiThread(this::finish);
        } catch (IllegalStateException e) {
            // La cámara se está cerrando.
        }
    }
    private void cierra() {
        abriendo = false;
        if (camara != null) { camara.close(); camara = null; }
        if (hilo != null) {
            hilo.quitSafely();
            // Que no quede una imagen a medio leer.
            try { hilo.join(500); } catch (InterruptedException e) { Thread.currentThread().interrupt(); }
            hilo = null;
        }
        if (lector != null) { lector.close(); lector = null; }
    }
}
