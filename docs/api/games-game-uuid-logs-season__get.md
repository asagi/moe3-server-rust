# GET /games/:game_uuid/logs/:season

## 概要

- 指定したシーズンの外交メッセージ履歴を取得する API
- 認証任意（認証状態によって返却内容が変わる）

## HTTP

- Method: `GET`
- Path: `/games/:game_uuid/logs/:season`

## パスパラメータ

| パラメータ  | 型       | 説明                                                       |
| ----------- | -------- | ---------------------------------------------------------- |
| `game_uuid` | `string` | 対象の卓の UUID（UUID v7 形式）                            |
| `season`    | `string` | 対象シーズン（例: `"ready"` / `"1901s"` / `"debrief"` 等） |

## クエリストリング

| パラメータ | 型               | 必須 | 説明                                                                                                           |
| ---------- | ---------------- | ---- | -------------------------------------------------------------------------------------------------------------- |
| `after`    | `string \| null` | 任意 | 最後に取得したメッセージの UUID（UUID v7）。指定した UUID より後のメッセージのみ返す。未指定の場合は全件返す。 |

## ヘッダ

| ヘッダ                    | 必須 | 説明                                                                                         |
| ------------------------- | ---- | -------------------------------------------------------------------------------------------- |
| `Authorization`           | 任意 | `Bearer <access_token>`。無い・不正な場合は第三者として扱う                                  |
| `X-Impersonate-User-Name` | 任意 | 管理者による視点切り替え                                                                     |
| `X-Admin-View`            | 任意 | `all` を指定すると、管理者の場合はすべてのメッセージを全文で返す（下記「アクセス制御」参照） |

## アクセス制御

卓のステータスが `in_progress` の場合、リクエスト者の認証状態と担当 Power に応じてメッセージの可視性が変わる。

| kind           | 未認証 / 非参加者 | 参加者（担当 Power あり）                                                | 管理者 + `X-Admin-View: all` |
| -------------- | ----------------- | ------------------------------------------------------------------------ | ---------------------------- |
| `public`       | ✅ 全文           | ✅ 全文                                                                  | ✅ 全文                      |
| `ghost`        | ✅ 全文           | ✅ 全文                                                                  | ✅ 全文                      |
| `system`       | ✅ 全文           | ✅ 全文                                                                  | ✅ 全文                      |
| `personal`     | ❌ 非表示         | ✅ 自分が sender の場合のみ全文                                          | ✅ すべての国の分を全文      |
| `confidential` | ⚠️ masked         | ✅ 自分が sender か recipients に含まれる場合のみ全文、それ以外は masked | ✅ 全文                      |

- `masked`: `kind` が `"masked"`、`context` が `null` となる。`sender` / `recipients` / `created_at` は返却される。
- 卓のステータスが `in_progress` 以外の場合は、全員が全メッセージを取得できる（感想戦に入ったらすべての情報を公開する）。
- 管理人発言（`sender_kind: "admin"`）は `kind: "public"` なので、全員が取得できる。
- `ghost`（亡国会話）は、滅亡した国の公式声明。`public` と同じく全員が取得できる。
- 管理者（`is_admin`）が `X-Admin-View: all` を付けた場合は、卓のステータスに関係なくすべてのメッセージを全文で返す（`in_progress` 以外のときと同じ扱い）。
  - 管理者以外のユーザーが付けた場合は無視する（上表の未認証 / 非参加者・参加者として絞り込む）。
  - `X-Impersonate-User-Name` と同時に付けた場合は視点切り替えを優先し、`X-Admin-View` は無視する（切り替え先のユーザーとして絞り込む）。

## 成功レスポンス

- Status: `200 OK`

```json
{
  "messages": [
    {
      "message_uuid": "xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx",
      "sender": null,
      "sender_kind": "user",
      "sender_user": {
        "username": "asagix",
        "global_name": "あさぎ",
        "avatar_url": "https://cdn.discordapp.com/avatars/..."
      },
      "turn": "ready",
      "context": "よろしくお願いします。",
      "kind": "public",
      "recipients": null,
      "created_at": "2026-05-10 20:00",
      "notice": null
    },
    {
      "message_uuid": "xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx",
      "sender": "f",
      "sender_kind": "power",
      "sender_user": null,
      "turn": "1901s",
      "context": "フランスからの公式声明",
      "kind": "public",
      "recipients": null,
      "created_at": "2026-05-10 20:00",
      "notice": null
    },
    {
      "message_uuid": "xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx",
      "sender": "f",
      "sender_kind": "power",
      "sender_user": null,
      "turn": "1901s",
      "context": "秘密の提案",
      "kind": "confidential",
      "recipients": ["e", "g"],
      "created_at": "2026-05-10 20:00",
      "notice": null
    },
    {
      "message_uuid": "xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx",
      "sender": "a",
      "sender_kind": "power",
      "sender_user": null,
      "turn": "1901s",
      "context": null,
      "kind": "masked",
      "recipients": ["e", "g"],
      "created_at": "2026-05-10 20:00",
      "notice": null
    },
    {
      "message_uuid": "xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx",
      "sender": null,
      "sender_kind": "system",
      "sender_user": null,
      "turn": "1901s",
      "context": "1901 年春 のメインフェイズが開始されました。",
      "kind": "system",
      "recipients": null,
      "created_at": "2026-05-10 20:00",
      "notice": {
        "type": "start_season",
        "params": { "season": "1901s", "next_update_at": "2026-05-11 21:00" }
      }
    },
    {
      "message_uuid": "xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx",
      "sender": null,
      "sender_kind": "system",
      "sender_user": null,
      "turn": "1901s",
      "context": "German A Mun が配置されました。",
      "kind": "system",
      "recipients": null,
      "created_at": "2026-05-10 20:00",
      "notice": {
        "type": "unit_placed",
        "params": { "unit": { "power": "g", "kind": "a", "location": "mun" } }
      }
    }
  ]
}
```

### フィールド詳細

| フィールド     | 型                 | 説明                                                                                                                                         |
| -------------- | ------------------ | -------------------------------------------------------------------------------------------------------------------------------------------- |
| `message_uuid` | `string`           | メッセージの UUID（UUID v7）                                                                                                                 |
| `sender`       | `string \| null`   | 送信者の国コード（1文字）。`sender_kind` が `"power"` 以外は `null`                                                                          |
| `sender_kind`  | `string`           | 送信者種別。`"power"`（国の発言）/ `"user"`（開戦前夜・感想戦のユーザーの発言）/ `"admin"`（管理人発言）/ `"system"`（システムメッセージ）   |
| `sender_user`  | `object \| null`   | `sender_kind` が `"user"` のときの送信ユーザー（`username` / `global_name` / `avatar_url`）。それ以外は `null`。Discord の数値 ID は含めない |
| `turn`         | `string`           | 帰属ターン（例: `"1901s"`）                                                                                                                  |
| `context`      | `string \| null`   | メッセージ本文。`masked` の場合は `null`                                                                                                     |
| `kind`         | `string`           | 種別（`"public"` / `"confidential"` / `"masked"` / `"personal"` / `"ghost"` / `"system"`）                                                   |
| `recipients`   | `string[] \| null` | 宛先の国コード一覧。`confidential` / `masked` のみ設定され、それ以外は `null`                                                                |
| `created_at`   | `string`           | 送信日時（JST、`"YYYY-MM-DD HH:mm"` 形式）                                                                                                   |
| `notice`       | `object \| null`   | システムメッセージの種類と値（`type` / `params`）。`kind` が `"system"` 以外、または種類が不明な場合は `null`。詳細は下記                    |

### `notice`（システムメッセージの種類）

| フィールド | 型       | 説明                                                                                            |
| ---------- | -------- | ----------------------------------------------------------------------------------------------- |
| `type`     | `string` | 種類（下表）。今後増えることがあるため、フロントは知らない `type` のときは `context` を表示する |
| `params`   | `object` | 本文の組み立てに使った値。表示名ではなくコードで入る（下表）                                    |

- 国は国コード（例: `"g"`）、地域は地域コード（例: `"mun"` / `"stp_sc"`）、ユニット種別は `"a"`（陸軍）/ `"f"`（海軍）。
- `Unit` は [盤面取得 API](./games-game-uuid-board__get.md) の `units[]` と同じ形（`{ "power": "g", "kind": "a", "location": "mun" }`）。
- `username` は Discord のユーザー名（`@` なし）。Discord の数値 ID は含めない。
- `context`（本文）は従来どおり返す。
- `start_season` の `params`:
  - `season`: 開始したシーズン（`turn` と同じ形）。
  - `next_update_at`: 開始したメインフェイズの更新期限（JST、`"YYYY-MM-DD HH:mm"`）。メインフェイズが始まった時点の値で、合意進行の卓でも入る。本文には含まれない。
    - 卓主が後から延長しても書き換えない（延長の経緯は `next_update_at_changed` で分かる）。
    - 記録するようになる前のメッセージには無い（キー自体を含めない）。本文から逆算しても正確な値が分からないため、埋めない。
- `next_update_at_changed` の `params`（卓主が次回更新時刻を変えたとき）:
  - `next_update_at`: 変更後の次回更新時刻（JST、`"YYYY-MM-DD HH:mm"`）。
  - `daily_update_time`: 変更後の毎日の更新時刻（JST、`"HH:mm"`）。通常・定時進行の卓のメインフェイズで、時:分が今の毎日の更新時刻から変わったときだけ入る。それ以外（日付だけの変更・短期の卓・合意進行の卓・感想戦）と、入れるようになる前のメッセージでは、キー自体を含めない。
- `start_changed` の `params`（開戦前夜に卓主が開始日と更新時刻を変えたとき）:
  - `start_at`: 変更後の開始日時（JST、`"YYYY-MM-DD HH:mm"`）。次回更新時刻と同じ。
  - `first_period_hour`: 変更後の毎日の更新時刻（JST、`0`〜`23` の時）。
- 種類を保存するようになる前のシステムメッセージは、サーバー起動後の最初のアクセス時に本文から種類と値を逆算して埋める。逆算できない本文は `notice: null` のまま。

| `type`                         | `params`                                                                | 本文の例                                                                   |
| ------------------------------ | ----------------------------------------------------------------------- | -------------------------------------------------------------------------- |
| `game_created`                 | `{ "username": "alice" }`                                               | `@alice が募集を開始しました。`                                            |
| `player_joined`                | `{ "username": "alice" }`                                               | `@alice が参加を表明しました。`                                            |
| `ready`                        | `{}`                                                                    | `プレイヤーが揃い、担当国が割り当てられました。`                           |
| `aborted`                      | `{}`                                                                    | `プレイヤーが揃わなかったため、募集を終了します。`                         |
| `start_season`                 | `{ "season": "1901s", "next_update_at": "2026-11-28 23:00" }`（下記）   | `1901 年春 のメインフェイズが開始されました。`                             |
| `draw_proposed`                | `{}`                                                                    | `卓主によって講和が宣言されました。`                                       |
| `owner_absent`                 | `{}`                                                                    | `卓主が消息不明のため、自動的に講和の手続きが進められます。`               |
| `draw_rescinded`               | `{}`                                                                    | `卓主によって講和が撤回されました。`                                       |
| `solo`                         | `{ "power": "f" }`                                                      | `France による制覇が達成されました。お疲れさまでした。`                    |
| `draw`                         | `{}`                                                                    | `講和が成立しました。お疲れさまでした。`                                   |
| `closed`                       | `{}`                                                                    | `卓が閉鎖されました。`                                                     |
| `unit_placed`                  | `{ "unit": Unit }`                                                      | `German A Mun が配置されました。`                                          |
| `unit_replaced`                | `{ "old_unit": Unit, "new_unit": Unit }`                                | `German A Mun が Russian F StP(SC) に変更されました。`                     |
| `unit_removed`                 | `{ "unit": Unit }`                                                      | `German A Mun が除去されました。`                                          |
| `territory_set`                | `{ "province": "mun", "power": "g" }`                                   | `ミュンヘン の保有国が Germany に変更されました。`                         |
| `territory_replaced`           | `{ "province": "mun", "old_power": "a", "new_power": "g" }`             | `ミュンヘン の保有国が Austria から Germany に変更されました。`            |
| `territory_released`           | `{ "province": "mun", "old_power": "g" }`                               | `Germany が保有していた ミュンヘン が解放されました。`                     |
| `progress_mode_changed`        | `{}`                                                                    | `進行モードが定時進行から合意進行に変更されました。`                       |
| `progress_consented`           | `{ "power": "f" }`                                                      | `France が即時進行に合意しました。`                                        |
| `progress_consensus_rescinded` | `{ "power": "f" }`                                                      | `France が即時進行への合意を撤回しました。`                                |
| `progress_consensus_reached`   | `{}`                                                                    | `全ての生存国の合意を確認しました。メインフェイズをただちに終了します。`   |
| `next_update_at_changed`       | `{ "next_update_at": "2026-11-27 21:00" }`（JST、`"YYYY-MM-DD HH:mm"`） | `次回更新時刻が 2026-11-27 21:00 に変更されました。`                       |
| `next_update_at_changed`       | `{ "next_update_at": "2026-11-28 21:30", "daily_update_time": "21:30" }`（毎日の更新時刻も変わったとき） | `次回更新時刻が 2026-11-28 21:30 に変更されました（毎日の更新時刻も 21:30 になります）。` |
| `start_changed`                | `{ "start_at": "2026-12-06 21:00", "first_period_hour": 21 }`（下記）   | `開始日時が 2026-12-06 21:00 に変更されました（毎日の更新時刻は 21 時）。` |
| `power_returned`               | `{ "power": "i" }`                                                      | `Italy が無政府状態から復帰しました。`                                     |

## エラー

| Status | 説明                                     |
| ------ | ---------------------------------------- |
| `404`  | 指定した卓またはシーズンが存在しない場合 |
