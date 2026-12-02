# GET /games/:game_uuid/read-state

## 概要

- チャットの既読の位置（ユーザー × 卓）を取得する API
- 端末をまたいで同じ未読を出すために、フロントが localStorage に持っていた既読の位置をサーバーに保存する
- 未読の数え方（どの発言を未読とするか）はフロントが決める。サーバーは位置を保存して返すだけ
- 卓に参加しているかどうかは問わない（管理者モードの管理者もチャンネル一覧を使うため）
- 管理者の視点変更（`X-Impersonate-User-Name`）中は、切り替え先のユーザーの既読の位置を返す
- 更新は [初めて開いた時点の記録 API](./games-game-uuid-read-state-since__put.md) と [チャンネルの既読の位置の更新 API](./games-game-uuid-read-state-channels-channel-id__put.md) で行う

## HTTP

- Method: `GET`
- Path: `/games/:game_uuid/read-state`

## ヘッダ

- Authorization: 必須（`Bearer <access_token>`）

## パスパラメータ

- `game_uuid` (`string`): 対象卓の UUID（UUID v7 形式）

## 成功レスポンス

- Status: `200 OK`

```json
{
  "since": "0193a1b2-0000-7000-8000-000000000001",
  "channels": {
    "open": "0193a1c4-0000-7000-8000-000000000002",
    "efg": "0193a1d0-0000-7000-8000-000000000003"
  }
}
```

まだ記録がないとき（`404` にはしない）：

```json
{ "since": null, "channels": {} }
```

| フィールド | 型                       | 説明                                                                                                                   |
| ---------- | ------------------------ | ---------------------------------------------------------------------------------------------------------------------- |
| `since`    | `string \| null`         | 初めて卓を開いた時点の最新の発言の UUID。未記録は `null`。卓に発言がない時点で記録した場合は `""`（すべての発言が未読） |
| `channels` | `Record<string, string>` | チャンネル ID ごとの、最後に読んだ発言の UUID。記録のないチャンネルは含まない                                          |

### チャンネル ID

チャンネルはサーバーにはない概念で、フロントが発言から作る。サーバーは形だけを確かめる。

| チャンネル           | ID の形                                                   |
| -------------------- | --------------------------------------------------------- |
| オープンチャンネル   | `"open"`                                                  |
| 独り言               | 国のコード 1 文字（`"f"` など）                           |
| 密談                 | メンバーの国のコードを国の並び順でつなげたもの（`"efg"` など） |

## エラー

| Status | `code`             | 条件                                                         | `message`（例）          |
| ------ | ------------------ | ------------------------------------------------------------ | ------------------------ |
| `400`  | `invalid_request`  | `game_uuid` が有効な UUID でない                             | `"game_uuid is invalid"` |
| `401`  | `unauthorized`     | Authorization ヘッダが無い・形式不正・アクセストークン未登録 | `"unauthorized"`         |
| `404`  | `not_found`        | 卓が存在しない                                               | `"game not found"`       |
| `503`  | `repository_error` | データベース障害                                             | —                        |

## curl

```bash
curl '{base_path}/games/{game_uuid}/read-state' \
  -H 'Authorization: Bearer token-1'
```
