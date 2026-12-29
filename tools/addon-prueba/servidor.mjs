// Addon local de prueba: fuentes inventadas que sirven un vídeo propio. Uso: node servidor.mjs <vídeo> [puerto]
// LENTO=<bytes por segundo> frena el vídeo, para ver avanzar una descarga.
// SRT=<fichero> pone esos subtítulos en inglés, y FALLA=1,3 hace que esas fuentes no se abran, y CORTA=3 que se queden a mitad. Cada petición de vídeo se escribe en pantalla.
import { Transform } from 'node:stream';
import http from 'node:http';
import fs from 'node:fs';
const [video, port = 7999] = process.argv.slice(2);
const base = `http://127.0.0.1:${port}`;
const manifest = { id: 'local.prueba', version: '1.0.0', name: 'Prueba local', description: 'Fuentes de prueba', types: ['movie', 'series'], resources: ['stream', 'subtitles'], catalogs: [] };
const names = [
  'Obra.2160p.WEB-DL.DV.HDR10.HEVC.DDP5.1.Atmos.Latino-A|18.4', 'Obra.1080p.BluRay.x264.DTS.Castellano-B|9.1', 'Obra.2160p.REMUX.HDR10.HEVC.TrueHD.7.1.CASTELLANO.LATINO.ENG-C|61.7',
  'Obra.1080p.WEB-DL.H264.AAC2.0.Spanish-D|3.2', 'Obra.720p.HDTV.x264.ENG-E|1.1', 'Obra.1080p.WEBRip.x265.es-419-F|2.4', 'Obra.HDCAM.LATINO-G|1.0', 'Obra.1080p.WEB-DL.AV1-H|2.9',
  'Obra.720p.WEB-DL.H264.Castellano.Subs.English.French.German-I|1.6',
];
const streams = names.map((n, i) => {
  const [name, gb] = n.split('|');
  return { name: ['[TB+] Prueba', '[TB download] Prueba', 'Prueba'][i % 3], title: `${name}\n👤 ${90 - i * 7} 💾 ${gb} GB ⚙️ WebDePrueba`, url: `${base}/video?${i}`, behaviorHints: { filename: `${name}.mkv`, videoSize: Math.round(gb * 2 ** 30), bingeGroup: `g${i}`, proxyHeaders: { request: { 'X-Prueba': 'si' } } } };
});
streams.push({ name: 'Torrent', title: 'Obra.1080p.Castellano-T\n👤 12 💾 4 GB', infoHash: 'a'.repeat(40) }, { name: 'Mal', url: 'file:///C:/Windows/win.ini' });
const srt = (t) => `1\n00:00:00,500 --> 00:00:20,000\n${t}\n`;
http.createServer((q, r) => {
  const json = (o) => { r.setHeader('content-type', 'application/json'); r.end(JSON.stringify(o)); };
  if (q.url === '/manifest.json') return json(manifest);
  if (q.url.startsWith('/stream/')) console.log('fuentes', q.url);
  if (q.url.startsWith('/stream/')) return json({ streams });
  if (q.url.startsWith('/subtitles/')) return json({ subtitles: [{ id: 1, url: `${base}/lat.srt`, lang: 'spl' }, { id: 2, url: `${base}/cas.srt`, lang: 'spn' }, { id: 3, url: `${base}/eng.srt`, lang: 'eng' }] });
  if (q.url.endsWith('eng.srt') && process.env.SRT) return r.end(fs.readFileSync(process.env.SRT));
  if (q.url.endsWith('.srt')) return r.end(srt(q.url.includes('lat') ? 'Subtítulo latino' : q.url.includes('cas') ? 'Subtítulo castellano: ñ á ¿?' : 'English subtitle'));
  if (q.url.startsWith('/video')) {
    if (q.headers['x-prueba'] !== 'si') { r.statusCode = 403; return r.end(); }
    const n = q.url.split('?')[1], bad = (v) => (process.env[v] || '').split(',').includes(n);
    console.log('video', n, q.headers.range || '');
    if (bad('FALLA')) { r.statusCode = 500; return r.end(); }
    const size = fs.statSync(video).size, m = /bytes=(\d+)-(\d*)/.exec(q.headers.range || ''), a = m ? +m[1] : 0, b = m?.[2] ? +m[2] : size - 1;
    r.writeHead(m ? 206 : 200, { 'content-length': b - a + 1, 'accept-ranges': 'bytes', ...(m && { 'content-range': `bytes ${a}-${b}/${size}` }) });
    // Lo que falta del fichero no llega nunca.
    if (bad('CORTA') && b > size * 0.4) { if (a >= size * 0.4) return r.destroy(); const c = fs.createReadStream(video, { start: a, end: Math.floor(size * 0.4) }); c.on('end', () => r.destroy()); return c.pipe(r, { end: false }); }
    const s = fs.createReadStream(video, { start: a, end: b }); const slow = Number(process.env.LENTO); (slow ? s.pipe(new Transform({ transform(c, _, done) { setTimeout(() => done(null, c), (c.length / slow) * 1000); } })) : s).pipe(r); r.on('close', () => s.destroy()); return;
  }
  r.statusCode = 404; r.end();
}).listen(port, '127.0.0.1', () => console.log('listo', base));
