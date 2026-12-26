// Tele DLNA de mentira para probar "Enviar a la tele" en este equipo. Uso: node tele.mjs [segundos que dura el vídeo]
import dgram from 'node:dgram';
import http from 'node:http';
import os from 'node:os';
const ip = Object.values(os.networkInterfaces()).flat().find((i) => i.family === 'IPv4' && /^(10|192\.168|172\.(1[6-9]|2\d|3[01]))\./.test(i.address))?.address;
if (!ip) throw new Error('sin red local');
const duration = Number(process.argv[2] ?? 100);
const AV = 'urn:schemas-upnp-org:service:AVTransport:1';
let at = 0, since = 0; // Segundo en el que está y momento desde el que corre; 0 en pausa.
const now = () => Math.min(duration, at + (since ? (Date.now() - since) / 1000 : 0));
const clock = (s) => new Date(s * 1000).toISOString().slice(11, 19);
const server = http.createServer((q, r) => {
  if (q.method === 'GET') return r.end(`<root><device><friendlyName>Tele del salón (prueba)</friendlyName><serviceList><service><serviceType>${AV}</serviceType><controlURL>/control</controlURL></service></serviceList></device></root>`);
  let body = '';
  q.on('data', (d) => { body += d; }).on('end', async () => {
    const action = /#(\w+)/.exec(q.headers.soapaction)?.[1];
    if (action !== 'GetPositionInfo') console.log(action, /<Target>(.*?)</.exec(body)?.[1] ?? '');
    if (action === 'SetAVTransportURI') {
      at = 0; since = 0;
      const v = await fetch(/<CurrentURI>(.*?)</.exec(body)[1].replaceAll('&amp;', '&'), { headers: { range: 'bytes=0-99' } });
      console.log('vídeo:', v.status, v.headers.get('content-type'), v.headers.get('content-range'), (await v.arrayBuffer()).byteLength, 'bytes');
    }
    if (action === 'Play') since ||= Date.now();
    if (action === 'Pause') { at = now(); since = 0; }
    if (action === 'Seek') { at = clock2(/<Target>(.*?)</.exec(body)[1]); if (since) since = Date.now(); }
    if (action === 'Stop') { at = 0; since = 0; }
    r.end(`<r><TrackDuration>${clock(duration)}</TrackDuration><RelTime>${clock(now())}</RelTime></r>`);
  });
});
const clock2 = (t) => t.split(':').reduce((a, p) => a * 60 + Number(p), 0);
server.listen(0, ip, () => {
  const url = `http://${ip}:${server.address().port}/tele.xml`;
  const s = dgram.createSocket({ type: 'udp4', reuseAddr: true });
  s.on('message', (m, from) => { if (String(m).includes('M-SEARCH')) s.send(`HTTP/1.1 200 OK\r\nST: ${AV}\r\nLOCATION: ${url}\r\n\r\n`, from.port, from.address); });
  s.bind(1900, () => { s.addMembership('239.255.255.250', ip); console.log('lista'); });
});
