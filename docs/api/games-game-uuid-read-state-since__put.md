# PUT /games/:game_uuid/read-state/since

## 概要

- 初めて卓を開いた時点の既読の位置（`since`）を記録する API
- フロントは、初めて卓を開いたときに、その時点の最新の発言の UUID を送る。それまでの発言はすべて既読になり、覚えていないチャンネル（あとからできた密談など）は、`since` より新しい発言が未読になる
- **すでに `since` があるときは何もしない**（上書きしない）。何度呼んでも結果は同じ（冪等）
- 卓に発言がまだないときは `message_uuid: null` を送る。`since` は `""` として記録され、すべての発言が未読になる
- 管理者の視点変更（`X-Impersonate-User-Name`）中は、**何も記録せずに成功を返す**（管理者が見ただけで、そのユーザーの発言を既読にしないため）
- 卓に参加しているかどうかは問わない
- 記録したときは、同じユーザーが接続している、その卓の [SSE](./games-game-uuid-messages-stream__get.md) に `read_state` イベントを送る

## HTTP

- Method: `PUT`
- Path: `/games/:game_uuid/read-state/since`
- Content-Type: `application/json`

## ヘッダ

- Authorization: 必須（`Bearer <access_token>`）
- Content-Type: `application/json`

## パスパラメータ

- `game_uuid` (`string`): 対象卓の UUID（UUID v7 形式）

## リクエストボディ

```json
{ "message_uuid": "0193a1b2-0000-7000-8000-000000000001" }
```

| フィールド     | 型               | 必須 | 説明                                                                                         |
| -------------- | ---------------- | ---- | -------------------------------------------------------------------------------------------- |
| `message_uuid` | `string \| null` | 任意 | その時点の最新の発言の UUID。卓に発言がないときは `null`（省略も `null` と同じ）。UUID の形だけを確かめ、その卓の発言かどうかは確かめない |

## 成功レスポンス

- Status: `200 OK`
- 記録後（何もしなかった場合はそのまま）の既読の位置を、[既読の位置の取得 API](./games-game-uuid-read-state__get.md) と同じ形で返す

```json
{ "since": "0193a1b2-0000-7000-8000-000000000001", "channels": {} }
```

## エラー

| Status | `code`             | 条件                                                         | `message`（例）             |
| ------ | ------------------ | ------------------------------------------------------------ | --------------------------- |
| `400`  | `invalid_request`  | `game_uuid` が有効な UUID でない                             | `"game_uuid is invalid"`    |
| `400`  | `invalid_request`  | `message_uuid` が UUID の形でない                            | `"message_uuid is invalid"` |
| `401`  | `unauthorized`     | Authorization ヘッダが無い・形式不正・アクセストークン未登録 | `"unauthorized"`            |
| `404`  | `not_found`        | 卓が存在しない                                               | `"game not found"`          |
| `422`  | —                  | リクエストボディが JSON として不正（axum の既定のエラー）    | —                           |
| `503`  | `repository_error` | データベース障害                                             | —                           |

## curl

```bash
curl -X PUT '{base_path}/games/{game_uuid}/read-state/since' \
  -H 'Authorization: Bearer token-1' \
  -H 'Content-Type: application/json' \
  -d '{"message_uuid":"0193a1b2-0000-7000-8000-000000000001"}'
```
