# PUT /admin/games/:game_uuid/territories/:code

## 概要

- 卓主または管理者（`is_admin` のアカウント）が卓の指定プロヴィンスの保有国を設定または変更する API
- 既に保有国が設定されている場合は新しい保有国に上書きする

## HTTP

- Method: `PUT`
- Path: `/admin/games/:game_uuid/territories/:code`
- Content-Type: `application/json`

## ヘッダ

- Authorization: 必須（`Bearer <access_token>`）
- Content-Type: `application/json`

## パスパラメータ

- `game_uuid` (`string`): 対象の卓の UUID（UUID v7 形式）
- `code` (`string`): プロヴィンスコード（例: `par`, `lon`, `bud`）

## リクエストボディ

```json
{
  "power": "f",
  "season": "1901s"
}
```

### `power` (`string`)

- 担当国1文字コード: `a | e | f | g | i | r | t`

### `season` (`string`)

- 対象フェイズを指定するシーズン文字列（例: `"ready"`, `"1901s"`, `"1901f"`）
- 形式: `"ready"`（開戦前夜）または `<年4桁><s|f>`（大文字小文字不問）
- 現在の最新フェイズのシーズンと一致しない場合は `409 Conflict`

## 成功レスポンス

- Status: `200 OK`

```json
{
  "game_uuid": "019715e1-b123-7abc-8def-000000000001",
  "code": "par",
  "power": "f"
}
```

## エラー形式

```json
{
  "code": "invalid_request | unauthorized | not_found | forbidden | phase_conflict | repository_error",
  "message": "人間向け説明"
}
```

## エラーケース

### `400 Bad Request` — `code: invalid_request`

| 条件                                                | `message`                                                           |
| --------------------------------------------------- | ------------------------------------------------------------------- |
| Authorization ヘッダ欠落                            | `"authorization header is required"`                                |
| Authorization 形式不正（Bearer プレフィックスなし） | `"authorization must start with 'Bearer <token>'"`                  |
| アクセストークン空（Bearer 後が空文字）             | `"access token is required"`                                        |
| `game_uuid` が有効な UUID でない                    | `"game_uuid is invalid"`                                            |
| `code` が無効なプロヴィンスコード                   | `"invalid code: <code>"`                                            |
| `power` が無効な国コード                            | `"invalid power: <power>"`                                          |
| `season` が無効な形式                               | `"season must be 'ready' or in the format like '1901s' or '1901f'"` |

### `401 Unauthorized` — `code: unauthorized`

| 条件                                                        | `message`        |
| ----------------------------------------------------------- | ---------------- |
| アクセストークン未登録（DB にユーザーレコードが存在しない） | `"unauthorized"` |

### `403 Forbidden` — `code: forbidden`

| 条件                                                             | `message`                                                       |
| ---------------------------------------------------------------- | --------------------------------------------------------------- |
| リクエストユーザーが当該卓の卓主でも管理者でもない               | `"user is neither the owner of this game nor an administrator"` |
| 卓が終了している（`closed` / `aborted`）                         | `"territories cannot be set in a finished game"`                |
| 卓にフェイズが存在しない                                         | `"game has no phases"`                                          |
| 最新フェイズが開戦前夜・メインフェイズ以外（撤退・調整・感想戦） | `"territories can only be set during a ready or main phase"`    |

### `404 Not Found` — `code: not_found`

| 条件                             | `message`                                               |
| -------------------------------- | ------------------------------------------------------- |
| 指定した UUID の卓が存在しない   | `"game not found"`                                      |
| 指定したコードが海洋プロヴィンス | `"cannot set territory ownership for a water province"` |

### `409 Conflict` — `code: phase_conflict`

| 条件                                               | `message`          |
| -------------------------------------------------- | ------------------ |
| 指定した `season` が現在の最新フェイズと一致しない | `"phase conflict"` |

### `500 Internal Server Error` — `code: repository_error`

| 条件             | `message`                 |
| ---------------- | ------------------------- |
| データベース障害 | `"repository error: ..."` |

## ビジネスルール

- 権限: 卓主または管理者（`users.is_admin`）のみ操作可能。`X-Impersonate-User-Name` 付きのリクエストは成り代わり先のアカウントとして判定する
- フェイズ制限: 最新フェイズが開戦前夜（`Ready`）またはメインフェイズ（`SpringMain` / `FallMain`）のときのみ操作可能。撤退フェイズ・調整フェイズ・感想戦では操作できない
- 終了した卓（`closed` / `aborted`）では操作できない
- 編集対象は最新フェイズのみ（`season` で指定し、最新フェイズと一致しない場合は `409`）
- 対象: 補給都市でない陸地も対象（海洋プロヴィンスは対象外）
- 海洋プロヴィンス不可: 海洋プロヴィンスへの保有国設定は 404 を返す
- 既存保有国置換: 同じプロヴィンスに既存の保有国がある場合は上書きする
- システムメッセージ: 保有国の状態が変化した場合のみメッセージ DB に追記（同じ状態への再適用では追記しない）
- 滅亡時の占領解除: 占領の解除・置き換えで元の国がユニットも補給都市も持たなくなった場合（滅亡）、その国の残りの占領情報もすべて外し、外した地域ごとに占領解放（`territory_released`）のシステムメッセージを追記する。新しく占領を設定した国は対象外（滅亡している国に占領を設定しても外さない）。開戦前夜では行わない（どの国も滅亡していない扱い）
