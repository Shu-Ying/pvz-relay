"""PvZ operations for NoneBot2, FastAPI and OneBot v11."""
import asyncio
import hashlib
import hmac
import json
import os
import re
import tempfile
import time
from datetime import datetime, timedelta, timezone
from pathlib import Path

import httpx
import nonebot
from fastapi import HTTPException, Request
from nonebot import logger, on_command
from nonebot.adapters.onebot.v11 import Bot, Message, MessageEvent, MessageSegment
from nonebot.params import CommandArg

driver = nonebot.get_driver()
app = nonebot.get_app()


def setting(key, default=''):
    return getattr(driver.config, key.lower(), os.getenv(key, default))


def ids(value):
    if isinstance(value, str):
        value = json.loads(value) if value.startswith('[') else value.split(',')
    return {int(v) for v in value if str(v).strip().isdigit()}


BASE = str(setting('PVZ_DEBIAN_BASE_URL', 'http://43.143.70.57:8765')).rstrip('/')
SECRET = str(setting('PVZ_SHARED_SECRET')).encode()
if VERSION.name.lower() != 'version.json':
    raise RuntimeError('PVZ_VERSION_JSON_PATH must end in version.json')
if len(SECRET) < 32:
    raise RuntimeError('PVZ_SHARED_SECRET must contain at least 32 bytes')
VERSION = Path(setting('PVZ_VERSION_JSON_PATH', 'C:/Users/Administrator/Desktop/PVZ/releases/version.json'))
GROUPS = ids(setting('PVZ_NOTIFY_GROUP_IDS'))
ADMINS = ids(setting('PVZ_ADMIN_QQ_IDS')) | ids(driver.config.superusers)
COOLDOWN = int(setting('PVZ_QUERY_COOLDOWN_SEC', 10))
BEIJING = timezone(timedelta(hours=8))
lock = asyncio.Lock()
cooldowns = {}
sent = {}
monitor_task = None


def digest(data):
    return hashlib.sha256(data).hexdigest()


def replace_manifest(data, expected):
    checksum = digest(data)
    if expected is not None and not hmac.compare_digest(checksum.encode(), expected.encode()):
        raise ValueError('sha256 mismatch')
    if not 0 < len(data) <= 65536:
        raise ValueError('invalid size')
    obj = json.loads(data.decode('utf-8'), parse_constant=lambda v: int(v))
    if (not isinstance(obj, dict) or type(obj.get('min_protocol')) is not int
            or obj['min_protocol'] <= 0 or not isinstance(obj.get('changelog'), str)
            or not re.fullmatch(r'\d+\.\d+\.\d+(?:-[a-zA-Z0-9.-]+)?', obj.get('latest_version', ''), re.ASCII)):
        raise ValueError('invalid version')
    for name in ('windows', 'android'):
        item = obj.get(name)
        if (not isinstance(item, dict) or not re.fullmatch('https://[^/ ]+/.+', item.get('url', ''))
                or not re.fullmatch('[a-f0-9]{64}', item.get('sha256', ''))):
            raise ValueError('invalid platform')
    if not VERSION.exists() or digest(VERSION.read_bytes()) != checksum:
        VERSION.parent.mkdir(parents=True, exist_ok=True)
        with tempfile.NamedTemporaryFile(dir=VERSION.parent, delete=False) as f:
            tmp = Path(f.name)
            try:
                f.write(data)
                f.flush()
                os.fsync(f.fileno())
            except BaseException:
                f.close()
                tmp.unlink(missing_ok=True)
                raise
        try:
            os.replace(tmp, VERSION)
        finally:
            tmp.unlink(missing_ok=True)
        logger.info(f'PvZ synced {checksum}')
    return obj['latest_version'], checksum


async def authorized(request):
    if not hmac.compare_digest(request.headers.get('authorization', '').encode(), b'Bearer ' + SECRET):
        raise HTTPException(401)
    return await request.body()


@app.post('/internal/pvz/version')
async def version(request: Request):
    data = await authorized(request)
    async with lock:
        try:
            _, checksum = replace_manifest(data, request.headers.get('x-pvz-sha256'))
        except (TypeError, ValueError) as exc:
            raise HTTPException(400, 'Invalid manifest') from exc
    return {'ok': True, 'sha256': checksum}


async def deliver(text, private=False, key=None):
    bot = next((b for b in nonebot.get_bots().values() if isinstance(b, Bot)), None)
    targets = ADMINS if private else GROUPS
    if not bot or not targets:
        return False
    ok = True
    for target in targets:
        if key and (key, target) in sent:
            continue
        try:
            if private:
                await bot.send_private_msg(user_id=target, message=MessageSegment.text(text))
            else:
                await bot.send_group_msg(group_id=target, message=MessageSegment.text(text))
            if key:
                sent[key, target] = True
                if len(sent) > 4096:
                    sent.pop(next(iter(sent)))
        except Exception:
            logger.exception('PvZ delivery failed')
            ok = False
    return ok


@app.post('/internal/pvz/notify')
async def notify(request: Request):
    raw = await authorized(request)
    try:
        data = json.loads(raw)
        event = data['event']
        when = datetime.fromtimestamp(data['execute_at'], BEIJING).strftime('%m-%d %H:%M:%S')
        label = {
            'scheduled': f'预计北京时间 {when} 停服更新，空服可能提前。',
            'warning_15m': f'即将维护（北京时间 {when}），已停止创建房间。',
            'completed': '房间服更新完成，可以重新连接。',
            'client_only_live': '客户端已更新，无需停服。',
            'cancelled': '已取消维护预约。',
            'rollback_failed': f"更新验活失败，请检查回滚状态。{data.get('reason', '')} {data.get('rollback_error', '')}\n{data.get('log_tail', '')}",
        }[event]
        text = f"PvZ {data['version']} {label}"
    except (KeyError, TypeError, ValueError, OverflowError) as exc:
        raise HTTPException(400) from exc
    if not await deliver(text, event == 'rollback_failed', digest(raw)):
        raise HTTPException(503)
    return {'ok': True}


async def query(path='/health', method='GET'):
    headers = {}
    if path.startswith('/admin/'):
        ts = str(int(time.time()))
        canonical = '\n'.join((ts, method, path, digest(b'')))
        headers = {'X-Pvz-Timestamp': ts,
                   'X-Pvz-Signature': hmac.new(SECRET, canonical.encode(), hashlib.sha256).hexdigest()}
    async with httpx.AsyncClient(timeout=5, trust_env=False) as client:
        response = await asyncio.wait_for(client.request(method, BASE + path, headers=headers), 5)
    if method == 'POST' and response.status_code == 409:
        return response.json()
    response.raise_for_status()
    if path == '/admin/version/latest':
        return replace_manifest(response.content, response.headers['X-Pvz-Sha256'])
    obj = response.json()
    if not isinstance(obj, dict):
        raise ValueError('invalid response')
    if path == '/health' and obj.get('status') != 'ok' and obj.get('ok') is not True:
        raise ValueError('unhealthy')
    return obj


async def sync_version():
    async with lock:
        return await query('/admin/version/latest')


async def monitor():
    failures = 0
    alerted = False
    while True:
        try:
            await query()
        except Exception:
            failures += 1
            if failures >= 3 and not alerted:
                alerted = await deliver('PvZ 房间服连续三次健康检查失败。', True)
        else:
            failures = 0
            if alerted and await deliver('PvZ 房间服已恢复。', True):
                alerted = False
        await asyncio.sleep(60)


@driver.on_bot_connect
async def connected(bot: Bot):
    global monitor_task
    if monitor_task is None or monitor_task.done():
        monitor_task = asyncio.create_task(monitor())
    try:
        await sync_version()
    except Exception:
        logger.exception('PvZ startup sync failed')


@driver.on_shutdown
async def shutdown():
    if monitor_task:
        monitor_task.cancel()


pvz = on_command('pvz', aliases={'在线'}, priority=5, block=True)


@pvz.handle()
async def handle(event: MessageEvent, args: Message = CommandArg()):
    uid = event.user_id
    action = args.extract_plain_text().strip()
    if action and uid not in ADMINS:
        await pvz.finish('仅管理员可使用运维指令。')
    if uid not in ADMINS:
        now = time.monotonic()
        if cooldowns.get(uid, 0) > now:
            return
        cooldowns[uid] = now + COOLDOWN
    try:
        if not action:
            data = await query()
            current = data.get('release_version') or data.get('version', 'unknown')
            text = f"当前在线 {data['online_clients']} 人 · {data['active_rooms']} 房间，服务端 {current}"
            p = data.get('pending_update')
            if p:
                minutes, seconds = divmod(p['remaining_sec'], 60)
                text += f"\n距离维护升级至 {p['target_version']} 还剩 {minutes:02}:{seconds:02}"
                if p['draining']:
                    text += '，已停止创建房间'
            else:
                text += '，暂无维护预约'
        elif action == '同步版本':
            version_number, checksum = await sync_version()
            text = f'已同步 v{version_number}，SHA-256 {checksum}'
        elif action in ('立即更新', '取消更新'):
            command = 'now' if action == '立即更新' else 'cancel'
            result = await query('/admin/update/' + command, 'POST')
            text = result['message'] + ' ' + result.get('target_version', result.get('cancelled_version', ''))
        else:
            text = '可用指令为 /pvz、/pvz 立即更新、/pvz 取消更新、/pvz 同步版本'
    except Exception:
        logger.exception('PvZ query failed')
        text = '房间服请求失败，请稍后重试。'
    await pvz.finish(MessageSegment.text(text))
