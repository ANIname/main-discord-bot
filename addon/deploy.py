#!/usr/bin/env python3
"""Деплой аддона на Home Assistant из CI через websocket-команду supervisor/api.
Секреты берутся из окружения CI (GitHub Secrets), в логи не печатаются.
Нужно: HA_URL (адрес HA, доступный из интернета), HA_TOKEN (долгоживущий токен админа),
DISCORD_TOKEN, ANTHROPIC_API_KEY, GUILD_ID, WELCOME_CHANNEL_ID, RULES_CHANNEL_ID, ADDON_VERSION."""
import asyncio, json, os, sys, time
import websockets

REPO = "https://github.com/ANIname/main-discord-bot"
SUFFIX = "main_discord_bot"


class Ha:
    def __init__(self, ws):
        self.ws, self.n = ws, 0

    async def call(self, endpoint, method="get", data=None):
        self.n += 1
        msg = {"id": self.n, "type": "supervisor/api", "endpoint": endpoint, "method": method}
        if data is not None:
            msg["data"] = data
        await self.ws.send(json.dumps(msg))
        while True:
            r = json.loads(await self.ws.recv())
            if r.get("id") == self.n:
                if not r.get("success"):
                    raise RuntimeError(f"{method} {endpoint}: {json.dumps(r.get('error', r))[:300]}")
                return r.get("result")


async def soft(ha, endpoint):
    try:
        await ha.call(endpoint, "post")
    except RuntimeError as e:
        print("предупреждение (продолжаем ждать):", e)


async def find(ha):
    """Ищем в каталоге магазина (/store): /addons показывает только УСТАНОВЛЕННЫЕ аддоны."""
    res = await ha.call("/store")
    a = next((a for a in res["addons"] if a["slug"].endswith("_" + SUFFIX)), None)
    if a and a.get("installed"):
        info = await ha.call(f"/addons/{a['slug']}/info")
        a = {**a, "current": info["version"]}
    return a


async def main():
    if not os.environ.get("HA_TOKEN") or not os.environ.get("HA_URL"):
        print("HA_URL/HA_TOKEN не заданы в секретах: деплой пропущен")
        return
    url = os.environ["HA_URL"].rstrip("/").replace("https://", "wss://").replace("http://", "ws://")
    async with websockets.connect(url + "/api/websocket", max_size=None) as ws:
        await ws.recv()
        await ws.send(json.dumps({"type": "auth", "access_token": os.environ["HA_TOKEN"]}))
        if json.loads(await ws.recv()).get("type") != "auth_ok":
            raise SystemExit("HA отклонил токен")
        ha = Ha(ws)
        # Закрытый пакет ghcr: Supervisor тянет образ с токеном (read:packages). Для публичного пакета не нужно.
        if os.environ.get("GHCR_USER") and os.environ.get("GHCR_TOKEN"):
            await ha.call("/docker/registries", "post", {"ghcr.io": {"username": os.environ["GHCR_USER"], "password": os.environ["GHCR_TOKEN"]}})
        # 1. Репозиторий аддонов (идемпотентно) и обновление каталога
        repos = await ha.call("/store/repositories")
        if not any(r.get("source") == REPO for r in repos):
            await ha.call("/store/repositories", "post", {"repository": REPO})
        try:
            await ha.call("/store/reload", "post")
        except RuntimeError as e:
            print("предупреждение:", e)
        # 2. Установка или обновление до нужной версии (ждём, пока образ появится в каталоге)
        want = os.environ["ADDON_VERSION"]
        for _ in range(6):
            a = await find(ha)
            if a and (a.get("version_latest") or a.get("version")) == want:
                break
            try:
                await ha.call("/store/reload", "post")
            except RuntimeError as e:
                print("предупреждение:", e)
            time.sleep(10)
        else:
            seen = [(x["slug"], x["version"]) for x in (await ha.call("/store"))["addons"] if "discord" in x["slug"] or "discord" in x["name"].lower()]
            repos = [r.get("source") for r in await ha.call("/store/repositories")]
            raise SystemExit(f"в каталоге нет версии {want}; найдено: {seen}; репозитории: {repos}")
        slug = a["slug"]
        # Установка и обновление тянут образ дольше таймаута websocket: ошибку игнорируем и ждём результат опросом.
        if not a.get("installed"):
            await soft(ha, f"/store/addons/{slug}/install")
        elif a.get("current") != want:
            await soft(ha, f"/store/addons/{slug}/update")
        for _ in range(30):
            info = await ha.call(f"/addons/{slug}/info")
            if info["version"] == want:
                break
            await asyncio.sleep(10)
        else:
            raise SystemExit(f"аддон не дошёл до версии {want}: смотрите журнал Supervisor в HA")
        # 3. Настройки из секретов CI и перезапуск
        e = os.environ
        # Секрет Linked Roles можно задать прямо в настройках аддона: CI его не затирает, если в GitHub Secrets его нет.
        keep_secret = (info.get("options") or {}).get("lr_client_secret", "")
        options = {
            "discord_token": e["DISCORD_TOKEN"],
            "guild_id": e["GUILD_ID"],
            "welcome_channel_id": e.get("WELCOME_CHANNEL_ID", ""),
            "rules_channel_id": e.get("RULES_CHANNEL_ID", ""),
            "anthropic_api_key": e.get("ANTHROPIC_API_KEY", ""),
            "haiku_model": "claude-haiku-5-5",
            # Linked Roles: пустое значение = выключено
            "lr_application_id": e.get("LR_APPLICATION_ID", ""),
            "lr_client_secret": e.get("LR_CLIENT_SECRET") or keep_secret,
            "lr_public_url": e.get("LR_PUBLIC_URL", ""),
        }
        await ha.call(f"/addons/{slug}/options", "post", {"options": options})
        # После update Supervisor сам перезапускает аддон; наш restart в этот момент получает unknown_error (гонка).
        # Это не сбой деплоя: повторяем с паузой, затем ждём состояния started опросом.
        for attempt in range(3):
            try:
                await ha.call(f"/addons/{slug}/restart", "post")
                break
            except RuntimeError as err:
                print(f"предупреждение: restart, попытка {attempt + 1}/3: {err}")
                await asyncio.sleep(20)
        for _ in range(12):
            await asyncio.sleep(10)
            info = await ha.call(f"/addons/{slug}/info")
            if info["state"] == "started":
                break
        print("состояние:", info["state"], "версия:", info["version"])
        if info["state"] != "started":
            sys.exit("аддон не запустился: смотрите лог аддона в HA")


try:
    asyncio.run(main())
except RuntimeError as e:
    sys.exit(str(e))
