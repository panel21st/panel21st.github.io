"""Supabase de mentira para probar el panel en local (SOLO desarrollo).

- /rest/v1/*     -> PostgREST (127.0.0.1:54330), que habla con el Postgres local con schema.sql.
- /auth/v1/*     -> login de prueba: /authorize muestra las cuentas de auth.users para elegir una
                    (en vez de Discord) y /token entrega un JWT firmado con el secreto de PostgREST.
- /storage/v1/*  -> archivos en dev/storage.
- /realtime/v1/websocket -> Realtime (protocolo Phoenix vsn 1.0.0): reenvía los cambios que avisan los triggers de
                    dev/realtime.sql (pg_notify 'panel_cambios'). A diferencia de Supabase, no filtra por RLS.
Uso: python dev/gateway.py   (escucha en http://127.0.0.1:54321). Necesita psycopg en D:/pylibs.
"""
import base64, hashlib, hmac, html, json, os, socket, struct, subprocess, sys, threading, time, urllib.parse, urllib.request

sys.path.insert(0, r"D:\pylibs")
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

SECRETO = b"secreto-local-de-desarrollo-panel21-0123456789"
POSTGREST = "http://127.0.0.1:54330"
PSQL = [r"D:\pgsql\bin\psql.exe", "-h", "127.0.0.1", "-p", "54329", "-U", "postgres", "-d", "panel", "-tA"]
AQUI = os.path.dirname(os.path.abspath(__file__))
STORAGE = os.path.join(AQUI, "storage")


def b64(b):
    return base64.urlsafe_b64encode(b).rstrip(b"=").decode()


def jwt(sub, email):
    cab = b64(json.dumps({"alg": "HS256", "typ": "JWT"}).encode())
    exp = int(time.time()) + 3600
    cuerpo = b64(json.dumps({"sub": sub, "email": email, "role": "authenticated", "aud": "authenticated", "exp": exp}).encode())
    firma = b64(hmac.new(SECRETO, f"{cab}.{cuerpo}".encode(), hashlib.sha256).digest())
    return f"{cab}.{cuerpo}.{firma}", exp


def claims(token):
    try:
        p = token.split(".")[1]
        return json.loads(base64.urlsafe_b64decode(p + "=" * (-len(p) % 4)))
    except Exception:
        return {}


def sql(q):
    return subprocess.run(PSQL + ["-c", q], capture_output=True, text=True).stdout.strip()


def usuario(uid):
    # Como Supabase: la identidad de Discord sale de auth.identities (o del perfil, para las cuentas de demo).
    fila = sql(f"select u.email, coalesce(p.discord_id, i.provider_id, ''), coalesce(p.discord_usuario, i.identity_data->>'full_name', ''), "
               f"coalesce(p.nombre,'') from auth.users u left join perfiles p on p.id = u.id "
               f"left join lateral (select provider_id, identity_data from auth.identities where user_id = u.id and provider = 'discord' "
               f"order by created_at desc limit 1) i on true where u.id = '{uid}'")
    if not fila:
        return None
    email, did, dusr, nombre = fila.split("|")
    ids = [{"provider": "discord", "identity_data": {"provider_id": did, "name": dusr, "full_name": nombre}}] if did else []
    return {"id": uid, "email": email, "app_metadata": {"provider": "discord"}, "user_metadata": {"full_name": nombre}, "identities": ids}


def sesion(uid):
    u = usuario(uid)
    tok, exp = jwt(uid, u["email"] if u else "")
    return {"access_token": tok, "refresh_token": "r-" + uid, "expires_at": exp, "expires_in": 3600, "token_type": "bearer", "user": u}


# ------------------------------------------------------------------ Realtime

CLIENTES = {}  # socket -> {"lock": Lock, "suscripciones": {topic: [(id, tabla)]}}
CLIENTES_LOCK = threading.Lock()


def ws_enviar(sock, texto, lock):
    datos = texto.encode()
    n = len(datos)
    cab = bytes([0x81]) + (bytes([n]) if n < 126 else bytes([126]) + struct.pack(">H", n) if n < 65536 else bytes([127]) + struct.pack(">Q", n))
    with lock:
        sock.sendall(cab + datos)


def ws_recibir(sock):
    """Devuelve (opcode, bytes) o None si se cerró."""
    def leer(n):
        b = b""
        while len(b) < n:
            x = sock.recv(n - len(b))
            if not x:
                raise ConnectionError
            b += x
        return b
    try:
        b1, b2 = leer(2)
        n = b2 & 0x7F
        if n == 126:
            n = struct.unpack(">H", leer(2))[0]
        elif n == 127:
            n = struct.unpack(">Q", leer(8))[0]
        mascara = leer(4) if b2 & 0x80 else b"\0\0\0\0"
        datos = bytes(c ^ mascara[i % 4] for i, c in enumerate(leer(n)))
        return b1 & 0x0F, datos
    except (ConnectionError, OSError):
        return None


def escuchar_postgres():
    import psycopg
    while True:
        try:
            with psycopg.connect("host=127.0.0.1 port=54329 user=postgres dbname=panel", autocommit=True) as con:
                con.execute("listen panel_cambios")
                print("Realtime: escuchando cambios de Postgres", flush=True)
                for n in con.notifies():
                    repartir(json.loads(n.payload))
        except Exception as e:
            print("Realtime: reconectando a Postgres:", e, flush=True)
            time.sleep(2)


def repartir(cambio):
    cambio["schema"] = "public"
    cambio["commit_timestamp"] = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
    with CLIENTES_LOCK:
        destinos = list(CLIENTES.items())
    for sock, c in destinos:
        for topic, subs in c["suscripciones"].items():
            ids = [i for i, t in subs if t in (cambio["table"], "*")]
            if ids:
                msg = {"topic": topic, "event": "postgres_changes", "ref": None, "payload": {"ids": ids, "data": cambio}}
                try:
                    ws_enviar(sock, json.dumps(msg), c["lock"])
                except OSError:
                    pass


class H(BaseHTTPRequestHandler):
    def websocket(self):
        clave = self.headers.get("Sec-WebSocket-Key", "")
        acepta = base64.b64encode(hashlib.sha1((clave + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode()).digest()).decode()
        self.send_response(101)
        self.send_header("Upgrade", "websocket")
        self.send_header("Connection", "Upgrade")
        self.send_header("Sec-WebSocket-Accept", acepta)
        self.end_headers()
        sock = self.connection
        c = {"lock": threading.Lock(), "suscripciones": {}}
        with CLIENTES_LOCK:
            CLIENTES[sock] = c
        print("Realtime: cliente conectado", flush=True)
        siguiente = [1]
        try:
            while True:
                r = ws_recibir(sock)
                if r is None or r[0] == 8:
                    break
                op, datos = r
                if op == 9:  # ping
                    with c["lock"]:
                        sock.sendall(bytes([0x8A, len(datos)]) + datos)
                    continue
                if op != 1:
                    continue
                m = json.loads(datos)
                topic, evento, ref = m.get("topic"), m.get("event"), m.get("ref")
                respuesta = {}
                if evento == "phx_join":
                    subs, resp = [], []
                    for pc in m.get("payload", {}).get("config", {}).get("postgres_changes", []):
                        i = siguiente[0]; siguiente[0] += 1
                        subs.append((i, pc.get("table", "*")))
                        resp.append({"id": i, "event": pc.get("event", "*"), "schema": pc.get("schema", "public"), "table": pc.get("table", "*")})
                    c["suscripciones"][topic] = subs
                    respuesta = {"postgres_changes": resp}
                elif evento == "phx_leave":
                    c["suscripciones"].pop(topic, None)
                ws_enviar(sock, json.dumps({"topic": topic, "event": "phx_reply", "ref": ref, "payload": {"status": "ok", "response": respuesta}}), c["lock"])
        finally:
            with CLIENTES_LOCK:
                CLIENTES.pop(sock, None)
            print("Realtime: cliente desconectado", flush=True)
        self.close_connection = True

    def cors(self):
        self.send_header("Access-Control-Allow-Origin", self.headers.get("Origin") or "*")
        self.send_header("Access-Control-Allow-Credentials", "true")
        self.send_header("Access-Control-Allow-Headers", "*, authorization, apikey, content-type, prefer, range, x-upsert, cache-control, x-client-info")
        self.send_header("Access-Control-Allow-Methods", "GET, POST, PATCH, PUT, DELETE, OPTIONS, HEAD")
        self.send_header("Access-Control-Expose-Headers", "Content-Range, Content-Location, Preference-Applied")

    def responder(self, status, cuerpo=b"", tipo="application/json", extra=None):
        if isinstance(cuerpo, (dict, list)):
            cuerpo = json.dumps(cuerpo).encode()
        elif isinstance(cuerpo, str):
            cuerpo = cuerpo.encode()
        self.send_response(status)
        self.cors()
        for k, v in (extra or {}).items():
            self.send_header(k, v)
        if cuerpo:
            self.send_header("Content-Type", tipo)
        self.send_header("Content-Length", str(len(cuerpo)))
        self.end_headers()
        if self.command != "HEAD":
            self.wfile.write(cuerpo)

    def leer(self):
        n = int(self.headers.get("Content-Length") or 0)
        return self.rfile.read(n) if n else b""

    def do_OPTIONS(self):
        self.responder(204)

    def do_GET(self): self.ruta()
    def do_POST(self): self.ruta()
    def do_PATCH(self): self.ruta()
    def do_PUT(self): self.ruta()
    def do_DELETE(self): self.ruta()
    def do_HEAD(self): self.ruta()

    def log_message(self, fmt, *args):
        print(f"{self.command} {self.path[:140]} -> {args[1] if len(args) > 1 else ''}", flush=True)

    def ruta(self):
        u = urllib.parse.urlparse(self.path)
        q = dict(urllib.parse.parse_qsl(u.query))
        if u.path == "/realtime/v1/websocket" and self.headers.get("Upgrade", "").lower() == "websocket":
            return self.websocket()
        if u.path.startswith("/rest/v1/"):
            return self.proxy(u.path[len("/rest/v1"):] + (f"?{u.query}" if u.query else ""))
        if u.path == "/auth/v1/authorize":
            return self.elegir_cuenta(q)
        if u.path == "/auth/v1/entrar":
            destino = q.get("redirect_to", "http://localhost:8080/")
            sep = "&" if "?" in destino else "?"
            return self.responder(302, extra={"Location": f"{destino}{sep}code={q['uid']}"})
        if u.path == "/auth/v1/token":
            datos = json.loads(self.leer() or b"{}")
            uid = datos.get("auth_code") or (datos.get("refresh_token") or "")[2:]
            if not usuario(uid):
                return self.responder(400, {"error": "invalid_grant", "error_description": "Código inválido"})
            return self.responder(200, sesion(uid))
        if u.path == "/auth/v1/user":
            c = claims((self.headers.get("Authorization") or "")[7:])
            us = usuario(c.get("sub", "")) if c else None
            return self.responder(200 if us else 401, us or {"msg": "JWT inválido"})
        if u.path == "/auth/v1/logout":
            return self.responder(204)
        if u.path == "/auth/v1/user/identities/authorize":
            return self.responder(200, {"url": q.get("redirect_to", "http://localhost:8080/")})
        if u.path.startswith("/storage/v1/object/"):
            return self.storage(u.path[len("/storage/v1/object/"):])
        return self.responder(404, {"message": "No implementado en el entorno local"})

    def proxy(self, resto):
        cab = {k: v for k, v in self.headers.items() if k.lower() in ("authorization", "content-type", "prefer", "range", "range-unit", "accept", "content-profile", "accept-profile")}
        req = urllib.request.Request(POSTGREST + resto, data=self.leer() or None, method=self.command, headers=cab)
        try:
            r = urllib.request.urlopen(req)
            status, cuerpo, h = r.status, r.read(), r.headers
        except urllib.error.HTTPError as e:
            status, cuerpo, h = e.code, e.read(), e.headers
        extra = {k: v for k, v in h.items() if k.lower() in ("content-range", "preference-applied", "content-location")}
        self.responder(status, cuerpo, h.get("Content-Type") or "application/json", extra)

    def como_usuario(self, consulta, args, exige_fila=False):
        """Ejecuta la consulta con el rol y el usuario del JWT, para que apliquen las políticas RLS de Storage."""
        import psycopg
        c = claims((self.headers.get("Authorization") or "")[7:])
        if not c.get("sub"):
            return "Falta iniciar sesión"
        try:
            with psycopg.connect("host=127.0.0.1 port=54329 user=postgres dbname=panel") as con:
                con.execute("select set_config('request.jwt.claims', %s, true)", (json.dumps(c),))
                con.execute("set local role authenticated")
                filas = con.execute(consulta, args).fetchall() if exige_fila else con.execute(consulta, args)
                if exige_fila and not filas:
                    return "new row violates row-level security policy"
            return None
        except Exception as e:
            return str(e).splitlines()[0]

    def elegir_cuenta(self, q):
        filas = sql("select u.id, coalesce(p.nombre,''), coalesce(p.rango,0), coalesce(p.estado,'') from auth.users u left join perfiles p on p.id = u.id order by p.rango desc nulls last")
        destino = q.get("redirect_to", "http://localhost:8080/")
        items = ""
        for f in filas.splitlines():
            uid, nombre, rango, estado = f.split("|")
            link = "/auth/v1/entrar?" + urllib.parse.urlencode({"uid": uid, "redirect_to": destino})
            items += f'<li><a href="{html.escape(link)}">{html.escape(nombre)}</a> <small>rango {rango} · {estado}</small></li>'
        pagina = f"""<!doctype html><meta charset=utf-8><title>Entrar (local)</title>
<body style="font-family:system-ui;background:#1b1d27;color:#eee;max-width:520px;margin:10vh auto">
<h2>Entorno local: elegí una cuenta</h2><p>Reemplaza a Discord solo para pruebas.</p><ul style="line-height:2">{items}</ul></body>"""
        self.responder(200, pagina, "text/html; charset=utf-8")

    def storage(self, resto):
        if resto.startswith("public/"):
            resto = resto[len("public/"):]
        ruta = os.path.normpath(os.path.join(STORAGE, resto))
        if not ruta.startswith(STORAGE):
            return self.responder(400, {"message": "ruta inválida"})
        if self.command in ("POST", "PUT"):
            bucket, _, nombre = resto.partition("/")
            err = self.como_usuario("insert into storage.objects (bucket_id, name) values (%s, %s)", (bucket, nombre))
            if err:
                return self.responder(403, {"statusCode": "403", "error": "Unauthorized", "message": err})
            os.makedirs(os.path.dirname(ruta), exist_ok=True)
            with open(ruta, "wb") as f:
                f.write(self.leer())
            return self.responder(200, {"Key": resto})
        if self.command == "DELETE":
            datos = json.loads(self.leer() or b"{}")
            for pre in datos.get("prefixes", []):
                err = self.como_usuario("delete from storage.objects where bucket_id = %s and name = %s returning 1", (resto, pre), exige_fila=True)
                if err:
                    return self.responder(403, {"statusCode": "403", "error": "Unauthorized", "message": err})
                f = os.path.normpath(os.path.join(ruta, pre))
                if f.startswith(STORAGE) and os.path.isfile(f):
                    os.remove(f)
            return self.responder(200, [])
        if os.path.isfile(ruta):
            with open(ruta, "rb") as f:
                return self.responder(200, f.read(), "image/webp")
        return self.responder(404, {"message": "no existe"})


if __name__ == "__main__":
    print("Supabase local en http://127.0.0.1:54321", flush=True)
    threading.Thread(target=escuchar_postgres, daemon=True).start()
    ThreadingHTTPServer(("127.0.0.1", 54321), H).serve_forever()
