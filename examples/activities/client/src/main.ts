import { DiscordSDK, patchUrlMappings } from '@discord/embedded-app-sdk';

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const status = $('status');
const pokeBtn = $<HTMLButtonElement>('poke');

// Внутри Discord у страницы есть параметр frame_id. Без него работаем в «автономном» режиме:
// можно открыть в обычном браузере и посмотреть вёрстку без OAuth и без комнаты.
const insideDiscord = new URLSearchParams(location.search).has('frame_id');

interface State { players: { id: string; name: string; pokes: number }[]; total: number }

function render(s: State) {
  $('total').textContent = String(s.total);
  $('players').replaceChildren(
    ...s.players.map((p) => {
      const li = document.createElement('li');
      li.textContent = `${p.name}: ${p.pokes}`; // textContent, не innerHTML: имена приходят от людей
      return li;
    }),
  );
}

async function main() {
  if (!insideDiscord) {
    status.textContent = 'Автономный режим (не в Discord): данных нет.';
    render({ players: [{ id: '1', name: 'Демо', pokes: 3 }], total: 3 });
    return;
  }

  const sdk = new DiscordSDK(import.meta.env.VITE_DISCORD_CLIENT_ID);
  await sdk.ready();

  // Все запросы к внешним хостам идут через прокси Discord: URL mappings в портале разработчика.
  // Здесь достаточно относительных путей ('/api/...', '/ws'), а patchUrlMappings нужен для
  // сторонних хостов, если они появятся (пример: картинки/шрифты с вашего домена).
  patchUrlMappings([]);

  // 1. OAuth: код -> сервер -> токен.
  const { code } = await sdk.commands.authorize({
    client_id: import.meta.env.VITE_DISCORD_CLIENT_ID,
    response_type: 'code',
    prompt: 'none',
    // rpc.activities.write нужен для setActivity (Rich Presence), см. README.
    scope: ['identify', 'rpc.activities.write'],
  });
  const res = await fetch('/api/token', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ code }),
  });
  if (!res.ok) throw new Error(`token: ${res.status}`);
  const { access_token } = await res.json();
  const auth = await sdk.commands.authenticate({ access_token });
  status.textContent = `Привет, ${auth.user.global_name ?? auth.user.username}`;

  // 2. Комната активности по instanceId.
  const proto = location.protocol === 'https:' ? 'wss' : 'ws';
  const ws = new WebSocket(`${proto}://${location.host}/ws?instance_id=${encodeURIComponent(sdk.instanceId)}`);
  ws.onopen = () => {
    ws.send(JSON.stringify({ type: 'hello', access_token }));
    pokeBtn.disabled = false;
  };
  ws.onclose = () => { pokeBtn.disabled = true; status.textContent = 'Соединение закрыто'; };
  ws.onmessage = (e) => {
    const m = JSON.parse(e.data);
    if (m.type === 'state') {
      render(m);
      // 3. Rich Presence: статус активности виден всем в списке участников канала.
      void sdk.commands.setActivity({
        activity: {
          type: 0,
          details: `Тыков: ${m.total}`,
          state: `Игроков: ${m.players.length}`,
        },
      });
    }
  };
  pokeBtn.onclick = () => ws.send(JSON.stringify({ type: 'poke' }));

  // 4. События SDK: кто зашёл/вышел (независимо от нашего сервера).
  await sdk.subscribe('ACTIVITY_INSTANCE_PARTICIPANTS_UPDATE', (p) => {
    console.debug('участники Discord:', p.participants.length);
  });
}

main().catch((e) => { status.textContent = `Ошибка: ${e instanceof Error ? e.message : e}`; });
