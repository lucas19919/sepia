"""Google Drive and OneDrive or SharePoint, through their own APIs."""

from __future__ import annotations

import http.client
import json
import os
import posixpath
import re
import uuid
from urllib.parse import quote, urlencode, urlsplit

from ..base import OAuth, OwnError
from .common import (
    MOST_BYTES, ALLOW_LOCAL, ALREADY_THERE, GONE, LakeError, Unanswered, Address, _local, _segments, kind_of, _moment,
    _connection, _read_capped, Backend, MOST_ENTRIES, DEEPEST,
)


# Google Drive


GOOGLE_FOLDER_MIME = "application/vnd.google-apps.folder"
GOOGLE_EXPORT_MIME = {
    # As Office files, which keep headings, tables, every sheet and each slide. As text, a spreadsheet is its first sheet.
    "application/vnd.google-apps.document": "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    "application/vnd.google-apps.spreadsheet": "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    "application/vnd.google-apps.presentation": "application/vnd.openxmlformats-officedocument.presentationml.presentation",
}


class GoogleDrive(Backend):
    def __init__(self, address: Address):
        self.address = address
        local = _local(address.host) and os.environ.get(ALLOW_LOCAL, "").strip() == "1"
        if not local and not (address.host == "www.googleapis.com" or address.host.endswith(".googleapis.com")):
            raise LakeError("Google Drive's login must use googleapis.com")
        self.access_token = address.one("access_token")
        refresh, client_id, client_secret = address.one("refresh_token"), address.one("client_id"), address.one("client_secret")
        if not self.access_token and not (refresh and client_id and client_secret):
            raise LakeError("the Google Drive login needs an access token or refresh credentials")
        # The refresh token goes only to Google's token endpoint, or to the local fake's own.
        here = f"{address.scheme}://{address.host}" + (f":{address.port}" if address.port else "")
        token_url = f"{here}/token" if local else "https://oauth2.googleapis.com/token"
        self.oauth = None if self.access_token else OAuth(token_url, client_id, client_secret, refresh, "Google Drive")
        # The folder everything is in. With none given it's My Drive's own, looked up once it's needed.
        self.root_id = address.one("folder") or None
        self.api_prefix = (address.path or "/drive/v3").rstrip("/")
        self._local = local
        # What the last listing found, so reading several of its files doesn't list the drive again for each.
        self._found: dict[str, dict] = {}

    def _token(self, renew: bool = False) -> str:
        if self.oauth is None:
            return self.access_token
        try:
            return self.oauth.renew() if renew else self.oauth.token()
        except OwnError:
            raise LakeError("the lake refused the login while signing in to Google Drive. Sign in again in Build's Connect") from None

    def _request(self, method: str, target: str, headers: dict[str, str] | None = None, body: bytes | None = None, most: int | None = None) -> tuple[int, dict, bytes]:
        found = self._ask(method, target, headers, body, most)
        # A token that ran out is renewed once. A refused one changed nothing, so asking again is safe.
        if found[0] == 401 and self.oauth is not None:
            found = self._ask(method, target, headers, body, most, renew=True)
        return found

    def _ask(self, method: str, target: str, headers: dict[str, str] | None, body: bytes | None, most: int | None, renew: bool = False) -> tuple[int, dict, bytes]:
        hdrs = {"authorization": f"Bearer {self._token(renew)}"}
        if headers:
            hdrs.update(headers)
        conn = _connection(self.address.scheme, self.address.host, self.address.port)
        try:
            conn.request(method, target, body=body, headers=hdrs)
            reply = conn.getresponse()
            return reply.status, {k.lower(): v for k, v in reply.getheaders()}, _read_capped(reply, most)
        except (OSError, http.client.HTTPException):
            raise Unanswered("Google Drive didn't answer. Check Sepia can reach the internet") from None
        finally:
            conn.close()

    def _refused(self, status: int, doing: str) -> LakeError:
        if status in (401, 403):
            return LakeError(f"the lake refused the login ({status}) while {doing}. Check the Google Drive token and scopes")
        if status == 404:
            return LakeError(f"there's no file or folder at that path any more while {doing}")
        return LakeError(f"Google Drive answered {status} while {doing}. Try again")

    def check(self) -> None:
        q = urlencode({"pageSize": "1", "fields": "files(id)"})
        status, _, _ = self._request("GET", f"{self.api_prefix}/files?{q}")
        if status != 200:
            raise self._refused(status, "checking Google Drive")

    def _root(self) -> str:
        """The id of the folder everything is in. A listing also has what others shared with the account, which no
        folder of the account's holds, so an item only counts when this folder is above it."""
        if not self.root_id:
            status, _, data = self._request("GET", f"{self.api_prefix}/files/root?{urlencode({'fields': 'id'})}")
            if status != 200:
                raise self._refused(status, "looking for My Drive")
            try:
                self.root_id = str(json.loads(data)["id"])
            except (ValueError, KeyError, TypeError):
                raise LakeError("Google Drive didn't say which folder My Drive is. Try again, or give the login a folder's id") from None
        return self.root_id

    def _all_items(self) -> list[dict]:
        items: list[dict] = []
        page_token: str | None = None
        while True:
            params = {
                "q": "trashed=false",
                "pageSize": "1000",
                "fields": "nextPageToken,files(id,name,mimeType,size,modifiedTime,parents,owners(displayName,emailAddress),md5Checksum)",
            }
            if page_token:
                params["pageToken"] = page_token
            status, _, data = self._request("GET", f"{self.api_prefix}/files?{urlencode(params)}")
            if status != 200:
                raise self._refused(status, "listing Google Drive")
            try:
                parsed = json.loads(data)
            except ValueError:
                raise LakeError("Google Drive's listing couldn't be read") from None
            batch = parsed.get("files") or []
            items.extend(batch)
            if len(items) > MOST_ENTRIES:
                raise LakeError(f"Google Drive holds more than {MOST_ENTRIES} files and folders")
            page_token = parsed.get("nextPageToken")
            if not page_token:
                return items

    def _tree(self) -> tuple[dict[str, dict], dict[str, str]]:
        """Returns (by_path -> item, folder_path -> id)."""
        root = self._root()
        items = self._all_items()
        by_id = {str(it["id"]): it for it in items if isinstance(it, dict) and it.get("id")}
        memo: dict[str, str | None] = {}

        def path_of(fid: str, depth: int = 0) -> str | None:
            if fid in memo:
                return memo[fid]
            if depth > DEEPEST:
                return None
            it = by_id.get(fid)
            if not it:
                return None
            name = str(it.get("name") or "").replace("/", "_").strip()
            if not name or name.startswith("."):
                memo[fid] = None
                return None
            parents = it.get("parents") or []
            if root in parents:
                memo[fid] = name
                return name
            for p in parents:
                pp = path_of(str(p), depth + 1)
                if pp:
                    memo[fid] = f"{pp}/{name}"
                    return memo[fid]
            memo[fid] = None
            return None

        files_by_path: dict[str, dict] = {}
        folders_by_path: dict[str, str] = {}
        for fid, it in by_id.items():
            p = path_of(fid)
            if not p:
                continue
            if it.get("mimeType") == GOOGLE_FOLDER_MIME:
                folders_by_path[p] = fid
            else:
                files_by_path[p] = it
        return files_by_path, folders_by_path

    def listing(self, limit: int | None) -> tuple[list[dict], set[str]]:
        files_by_path, folders_by_path = self._tree()
        self._found = files_by_path
        files: list[dict] = []
        for path in sorted(files_by_path):
            it = files_by_path[path]
            owners = it.get("owners") or []
            owner = None
            if owners and isinstance(owners[0], dict):
                owner = owners[0].get("displayName") or owners[0].get("emailAddress")
            files.append({
                "path": path,
                "size": int(it.get("size") or 0),
                "modified": _moment(it.get("modifiedTime")),
                "kind": it.get("mimeType"),
                "owner": owner,
                "etag": it.get("md5Checksum") or it.get("modifiedTime"),
            })
            if limit is not None and len(files) >= limit:
                break
        return files, set(folders_by_path.keys())

    def fetch(self, path: str) -> tuple[bytes, dict]:
        it = self._found.get(path) or self._tree()[0].get(path)
        if not it:
            raise LakeError(GONE)
        if int(it.get("size") or 0) > MOST_BYTES:
            raise LakeError("the file is larger than 25 MB, which is the most Sepia opens")
        fid = quote(str(it["id"]), safe="")
        mime = str(it.get("mimeType") or "")
        if mime in GOOGLE_EXPORT_MIME:
            export_mime = GOOGLE_EXPORT_MIME[mime]
            target = f"{self.api_prefix}/files/{fid}/export?{urlencode({'mimeType': export_mime})}"
        else:
            export_mime = None
            target = f"{self.api_prefix}/files/{fid}?alt=media"
        status, headers, data = self._request("GET", target, most=MOST_BYTES)
        if status != 200:
            raise self._refused(status, "opening the file")
        return data, {"kind": export_mime or headers.get("content-type") or mime, "etag": it.get("md5Checksum") or it.get("modifiedTime")}

    def _ensure_folder(self, folder_path: str, folders_by_path: dict[str, str]) -> str:
        if not folder_path:
            return self._root()
        if folder_path in folders_by_path:
            return folders_by_path[folder_path]
        parent_path = posixpath.dirname(folder_path)
        parent_id = self._ensure_folder(parent_path, folders_by_path)
        meta: dict = {"name": posixpath.basename(folder_path), "mimeType": GOOGLE_FOLDER_MIME, "parents": [parent_id]}
        status, _, data = self._request("POST", f"{self.api_prefix}/files", headers={"content-type": "application/json"}, body=json.dumps(meta).encode("utf-8"))
        if status not in (200, 201):
            raise self._refused(status, "creating folder")
        fid = str(json.loads(data)["id"])
        folders_by_path[folder_path] = fid
        return fid

    def create(self, path: str, data: bytes | str, content_type: str | None = None) -> str:
        files_by_path, folders_by_path = self._tree()
        if path in files_by_path:
            raise LakeError(ALREADY_THERE)
        parent_id = self._ensure_folder(posixpath.dirname(path), folders_by_path)
        payload = data.encode("utf-8") if isinstance(data, str) else bytes(data)
        mime = content_type or kind_of(path)
        meta: dict = {"name": posixpath.basename(path), "parents": [parent_id]}
        boundary = f"sepia-{uuid.uuid4().hex}"
        body = (
            f"--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{json.dumps(meta)}\r\n"
            f"--{boundary}\r\nContent-Type: {mime}\r\n\r\n"
        ).encode("utf-8") + payload + f"\r\n--{boundary}--\r\n".encode("utf-8")
        upload_prefix = self.api_prefix if self.api_prefix.startswith("/upload") else f"/upload{self.api_prefix}"
        self.changing = True
        status, _, _ = self._request(
            "POST",
            f"{upload_prefix}/files?uploadType=multipart",
            headers={"content-type": f"multipart/related; boundary={boundary}"},
            body=body,
        )
        if status not in (200, 201):
            raise self._refused(status, "uploading the file")
        return path

    def relocate(self, path: str, target: str) -> str:
        files_by_path, folders_by_path = self._tree()
        if path not in files_by_path and target in files_by_path:
            return target
        if path not in files_by_path:
            raise LakeError(GONE)
        if target in files_by_path:
            raise LakeError(ALREADY_THERE)
        it = files_by_path[path]
        fid = quote(str(it["id"]), safe="")
        old_folder, new_folder = posixpath.dirname(path), posixpath.dirname(target)
        new_name = posixpath.basename(target)
        params: dict[str, str] = {}
        if new_folder != old_folder:
            params["addParents"] = self._ensure_folder(new_folder, folders_by_path)
            old_parents = it.get("parents") or []
            if old_parents:
                params["removeParents"] = ",".join(str(p) for p in old_parents)
        qs = f"?{urlencode(params)}" if params else ""
        self.changing = True
        status, _, _ = self._request(
            "PATCH",
            f"{self.api_prefix}/files/{fid}{qs}",
            headers={"content-type": "application/json"},
            body=json.dumps({"name": new_name}).encode("utf-8"),
        )
        if status != 200:
            raise self._refused(status, "moving the file")
        return target

    def remove(self, path: str) -> None:
        files_by_path, _ = self._tree()
        it = files_by_path.get(path)
        if not it:
            return
        fid = quote(str(it["id"]), safe="")
        self.changing = True
        status, _, _ = self._request(
            "PATCH",
            f"{self.api_prefix}/files/{fid}",
            headers={"content-type": "application/json"},
            body=json.dumps({"trashed": True}).encode("utf-8"),
        )
        if status not in (200, 204, 404):
            raise self._refused(status, "deleting the file")


# OneDrive / SharePoint (Microsoft Graph)


MS_SCOPE = "offline_access https://graph.microsoft.com/.default"
MS_DOWNLOAD_HOSTS = (".sharepoint.com", ".1drv.com", ".microsoft.com", ".live.com", ".windows.net")


class OneDrive(Backend):
    def __init__(self, address: Address):
        self.address = address
        local = _local(address.host) and os.environ.get(ALLOW_LOCAL, "").strip() == "1"
        if not local and not (address.host == "graph.microsoft.com" or address.host.endswith(".microsoft.com")):
            raise LakeError("OneDrive's login must use graph.microsoft.com")
        self.access_token = address.one("access_token")
        refresh, client_id, client_secret = address.one("refresh_token"), address.one("client_id"), address.one("client_secret")
        if not self.access_token and not (refresh and client_id and client_secret):
            raise LakeError("the OneDrive login needs an access token or refresh credentials")
        tenant = address.one("tenant") or "common"
        if not re.fullmatch(r"[A-Za-z0-9.-]{1,100}", tenant):
            raise LakeError("the OneDrive login's tenant isn't a tenant id or domain")
        # The refresh token goes only to Microsoft's sign-in for the tenant, or to the local fake's own. Microsoft
        # rotates it, and the worker keeps the new one sealed.
        here = f"{address.scheme}://{address.host}" + (f":{address.port}" if address.port else "")
        token_url = f"{here}/token" if local else f"https://login.microsoftonline.com/{tenant}/oauth2/v2.0/token"
        self.oauth = None if self.access_token else OAuth(token_url, client_id, client_secret, refresh, "OneDrive", scope=address.one("scope") or MS_SCOPE)
        self.drive_id = address.one("drive_id") or None
        self.root = "/".join(_segments(address.one("folder"), "folder"))
        self.api_prefix = (address.path or "/v1.0").rstrip("/")
        self._local = local

    def _drive_base(self) -> str:
        if self.drive_id:
            return f"{self.api_prefix}/drives/{quote(self.drive_id, safe='')}"
        return f"{self.api_prefix}/me/drive"

    def _full(self, path: str) -> str:
        return f"{self.root}/{path}".strip("/") if self.root else path.strip("/")

    def _item_path(self, rel: str, suffix: str = "") -> str:
        full = self._full(rel)
        if not full:
            return f"{self._drive_base()}/root{suffix}"
        encoded = "/".join(quote(seg, safe="-_.~") for seg in full.split("/"))
        return f"{self._drive_base()}/root:/{encoded}:{suffix}" if suffix else f"{self._drive_base()}/root:/{encoded}"

    def _token(self, renew: bool = False) -> str:
        if self.oauth is None:
            return self.access_token
        try:
            return self.oauth.renew() if renew else self.oauth.token()
        except OwnError:
            raise LakeError("the lake refused the login while signing in to OneDrive. Sign in again in Build's Connect") from None

    def _request(self, method: str, target: str, headers: dict[str, str] | None = None, body: bytes | None = None, most: int | None = None) -> tuple[int, dict, bytes]:
        found = self._ask(method, target, headers, body, most)
        # A token that ran out is renewed once. A refused one changed nothing, so asking again is safe.
        if found[0] == 401 and self.oauth is not None:
            found = self._ask(method, target, headers, body, most, renew=True)
        return found

    def _ask(self, method: str, target: str, headers: dict[str, str] | None, body: bytes | None, most: int | None, renew: bool = False) -> tuple[int, dict, bytes]:
        hdrs = {"authorization": f"Bearer {self._token(renew)}"}
        if headers:
            hdrs.update(headers)
        conn = _connection(self.address.scheme, self.address.host, self.address.port)
        try:
            conn.request(method, target, body=body, headers=hdrs)
            reply = conn.getresponse()
            return reply.status, {k.lower(): v for k, v in reply.getheaders()}, _read_capped(reply, most)
        except (OSError, http.client.HTTPException):
            raise Unanswered("OneDrive didn't answer. Check Sepia can reach the internet") from None
        finally:
            conn.close()

    def _refused(self, status: int, doing: str) -> LakeError:
        if status in (401, 403):
            return LakeError(f"the lake refused the login ({status}) while {doing}. Check the OneDrive token and permissions")
        if status == 404:
            return LakeError(f"there's no file or folder at that path any more while {doing}")
        if status in (409, 412):
            return LakeError(ALREADY_THERE)
        return LakeError(f"OneDrive answered {status} while {doing}. Try again")

    def check(self) -> None:
        status, _, _ = self._request("GET", self._drive_base())
        if status != 200:
            raise self._refused(status, "checking OneDrive")

    def listing(self, limit: int | None) -> tuple[list[dict], set[str]]:
        files: list[dict] = []
        folders: set[str] = set()
        queue: list[tuple[str, int]] = [("", 0)]
        seen = 0
        while queue:
            folder, depth = queue.pop(0)
            target = self._item_path(folder, "/children")
            while target:
                status, _, data = self._request("GET", target)
                if status != 200:
                    raise self._refused(status, "listing OneDrive")
                try:
                    parsed = json.loads(data)
                except ValueError:
                    raise LakeError("OneDrive's listing couldn't be read") from None
                for it in parsed.get("value") or []:
                    if not isinstance(it, dict):
                        continue
                    name = str(it.get("name") or "").strip()
                    if not name or name.startswith(".") or "/" in name:
                        continue
                    rel = f"{folder}/{name}" if folder else name
                    seen += 1
                    if seen > MOST_ENTRIES:
                        raise LakeError(f"OneDrive holds more than {MOST_ENTRIES} files and folders")
                    if "folder" in it:
                        folders.add(rel)
                        if depth < DEEPEST:
                            queue.append((rel, depth + 1))
                    else:
                        owner = ((it.get("createdBy") or {}).get("user") or {}).get("displayName")
                        mime = (it.get("file") or {}).get("mimeType")
                        files.append({
                            "path": rel,
                            "size": int(it.get("size") or 0),
                            "modified": _moment(it.get("lastModifiedDateTime")),
                            "kind": mime,
                            "owner": owner,
                            "etag": (it.get("eTag") or "").strip('"') or None,
                        })
                        if limit is not None and len(files) >= limit:
                            return files, folders
                next_link = parsed.get("@odata.nextLink")
                if next_link:
                    parts = urlsplit(str(next_link))
                    if (parts.hostname or "").lower() != self.address.host or parts.scheme != self.address.scheme:
                        raise LakeError("OneDrive pointed to another host while listing")
                    target = parts.path + (f"?{parts.query}" if parts.query else "")
                else:
                    target = ""
        return files, folders

    def fetch(self, path: str) -> tuple[bytes, dict]:
        status, headers, data = self._request("GET", self._item_path(path, "/content"), most=MOST_BYTES)
        if status in (301, 302, 303, 307) and headers.get("location"):
            parts = urlsplit(headers["location"])
            host = (parts.hostname or "").lower()
            allowed = (self._local and _local(host)) or (parts.scheme == "https" and any(host.endswith(h) for h in MS_DOWNLOAD_HOSTS))
            if not allowed or parts.username or parts.password:
                raise LakeError("OneDrive redirected the download to an unrecognised host")
            conn = _connection(parts.scheme, host, parts.port)
            try:
                conn.request("GET", parts.path + (f"?{parts.query}" if parts.query else ""), headers={"accept": "*/*"})
                reply = conn.getresponse()
                status, headers, data = reply.status, {k.lower(): v for k, v in reply.getheaders()}, _read_capped(reply, MOST_BYTES)
            except (OSError, http.client.HTTPException):
                raise Unanswered("OneDrive didn't answer while downloading the file") from None
            finally:
                conn.close()
        if status != 200:
            raise self._refused(status, "opening the file")
        return data, {"kind": headers.get("content-type"), "etag": (headers.get("etag") or "").strip('"') or None}

    def _exists(self, path: str) -> bool:
        status, _, _ = self._request("GET", self._item_path(path))
        if status == 200:
            return True
        if status == 404:
            return False
        raise self._refused(status, "looking for the file")

    def create(self, path: str, data: bytes | str, content_type: str | None = None) -> str:
        if self._exists(path):
            raise LakeError(ALREADY_THERE)
        payload = data.encode("utf-8") if isinstance(data, str) else bytes(data)
        self.changing = True
        status, _, _ = self._request(
            "PUT",
            self._item_path(path, "/content") + "?@microsoft.graph.conflictBehavior=fail",
            headers={"content-type": content_type or kind_of(path)},
            body=payload,
        )
        if status in (409, 412):
            raise LakeError(ALREADY_THERE)
        if status not in (200, 201):
            raise self._refused(status, "uploading the file")
        return path

    def relocate(self, path: str, target: str) -> str:
        here, there = self._exists(path), self._exists(target)
        if not here and there:
            return target
        if not here:
            raise LakeError(GONE)
        if there:
            raise LakeError(ALREADY_THERE)
        parent = self._full(posixpath.dirname(target))
        ref_path = f"/drive/root:/{parent}" if parent else "/drive/root:"
        self.changing = True
        status, _, _ = self._request(
            "PATCH",
            self._item_path(path),
            headers={"content-type": "application/json"},
            body=json.dumps({"name": posixpath.basename(target), "parentReference": {"path": ref_path}}).encode("utf-8"),
        )
        if status in (409, 412):
            raise LakeError(ALREADY_THERE)
        if status != 200:
            raise self._refused(status, "moving the file")
        return target

    def remove(self, path: str) -> None:
        self.changing = True
        status, _, _ = self._request("DELETE", self._item_path(path))
        if status not in (200, 204, 404):
            raise self._refused(status, "deleting the file")
