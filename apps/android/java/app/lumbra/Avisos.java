package app.lumbra;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.job.JobInfo;
import android.app.job.JobParameters;
import android.app.job.JobScheduler;
import android.app.job.JobService;
import android.content.ComponentName;
import android.content.Context;

/** Cada pocas horas mira, con Lumbra cerrada, si hay episodios nuevos de las series que se siguen. */
public final class Avisos extends JobService {
    static { System.loadLibrary("lumbra"); }
    /** Título y detalle de cada episodio nuevo, seguidos. */
    private static native String[] novedades(String dir);

    static void programa(Context c, boolean si) {
        JobScheduler j = (JobScheduler) c.getSystemService(JOB_SCHEDULER_SERVICE);
        if (!si) { j.cancel(1); return; }
        if (j.getPendingJob(1) == null)
            j.schedule(new JobInfo.Builder(1, new ComponentName(c, Avisos.class)).setPeriodic(6 * 3600 * 1000L).setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY).setPersisted(true).build());
    }
    @Override public boolean onStartJob(JobParameters p) {
        new Thread(() -> {
            String[] v = novedades(getFilesDir().getAbsolutePath());
            NotificationManager m = (NotificationManager) getSystemService(NOTIFICATION_SERVICE);
            m.createNotificationChannel(new NotificationChannel("episodios", "Lumbra", NotificationManager.IMPORTANCE_DEFAULT));
            PendingIntent abrir = PendingIntent.getActivity(this, 0, getPackageManager().getLaunchIntentForPackage(getPackageName()), PendingIntent.FLAG_IMMUTABLE);
            for (int i = 0; v != null && i + 1 < v.length; i += 2)
                m.notify(v[i].hashCode() | 1 << 29, new Notification.Builder(this, "episodios").setSmallIcon(android.R.drawable.ic_media_play).setContentTitle(v[i]).setContentText(v[i + 1]).setContentIntent(abrir).setAutoCancel(true).build());
            jobFinished(p, false);
        }, "avisos").start();
        return true;
    }
    @Override public boolean onStopJob(JobParameters p) { return true; }
}
