# PUT /games/:game_uuid/read-state/channels/:channel_id

## 概要

- チャンネルの既読の位置（最後に読んだ発言の UUID）を更新する API
- **今の値より新しいときだけ更新する**（古い UUID が来たら何もしない）。複数の端末から前後して届いても、既読の位置は戻らない
  - 発言の UUID は UUID v7 なので、文字列の大小で新旧を比べる
- `since` がまだないときに呼ばれてもエラーにしない（チャンネルだけ記録する）
- 管理者の視点変更（`X-Impersonate-User-Name`）中は、**何も記録せずに成功を返す**（管理者が見ただけで、そのユーザーの発言を既読にしないため）
- 卓に参加しているかどうかは問わない
- 更新したときは、同じユーザーが接続している、その卓の [SSE](./games-game-uuid-messages-stream__get.md) に `read_state` イベントを送る

## HTTP

- Method: `PUT`
- Path: `/games/:game_uuid/read-state/channels/:channel_id`
- Content-Type: `application/json`

## ヘッダ

- Authorization: 必須（`Bearer <access_token>`）
- Content-Type: `application/json`

## パスパラメータ

- `game_uuid` (`string`): 対象卓の UUID（UUID v7 形式）
- `channel_id` (`string`): チャンネル ID。`"open"` か、国のコード（`a` `e` `f` `g` `i` `r` `t`、小文字）の 1〜7 文字であることだけを確かめる（並び順やメンバーの妥当性は確かめない）。形は [既読の位置の取得 API](./games-game-uuid-read-state__get.md#チャンネル-id) を参照

## リクエストボディ

```json
{ "message_uuid": "0193a1d0-0000-7000-8000-000000000003" }
```

| フィールド     | 型       | 必須 | 説明                                                                                 |
| -------------- | -------- | ---- | ------------------------------------------------------------------------------------ |
| `message_uuid` | `string` | 必須 | 最後に読んだ発言の UUID。UUID の形だけを確かめ、その卓の発言かどうかは確かめない |

## 成功レスポンス

- Status: `200 OK`
- 更新後（何もしなかった場合はそのまま）の既読の位置を、[既読の位置の取得 API](./games-game-uuid-read-state__get.md) と同じ形で返す

```json
{
  "since": "0193a1b2-0000-7000-8000-000000000001",
  "channels": { "efg": "0193a1d0-0000-7000-8000-000000000003" }
}
```

## エラー

| Status | `code`             | 条件                                                         | `message`（例）               |
| ------ | ------------------ | ------------------------------------------------------------ | ----------------------------- |
| `400`  | `invalid_request`  | `game_uuid` が有効な UUID でない                             | `"game_uuid is invalid"`      |
| `400`  | `invalid_request`  | `channel_id` の形が不正                                      | `"channel_id is invalid"`     |
| `400`  | `invalid_request`  | `message_uuid` が無い・`null`                                | `"message_uuid is required"`  |
| `400`  | `invalid_request`  | `message_uuid` が UUID の形でない                            | `"message_uuid is invalid"`   |
| `401`  | `unauthorized`     | Authorization ヘッダが無い・形式不正・アクセストークン未登録 | `"unauthorized"`              |
| `404`  | `not_found`        | 卓が存在しない                                               | `"game not found"`            |
| `422`  | —                  | リクエストボディが JSON として不正（axum の既定のエラー）    | —                             |
| `503`  | `repository_error` | データベース障害                                             | —                             |

## curl

```bash
curl -X PUT '{base_path}/games/{game_uuid}/read-state/channels/efg' \
  -H 'Authorization: Bearer token-1' \
  -H 'Content-Type: application/json' \
  -d '{"message_uuid":"0193a1d0-0000-7000-8000-000000000003"}'
```
