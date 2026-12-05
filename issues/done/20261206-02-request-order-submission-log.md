# 命令の確定（PUT /orders）の記録を残す依頼

プレイヤーから「命令を入力して確定したはずなのに、解決されたのは前の命令だった。確定し忘れたかもしれないが、不具合なら調べてほしい」という問い合わせがあった。
今は確定したかどうかを後から確かめられない。

- `game_phase_orders` は上書きで、履歴が残らない（卓を保存するたびにフェイズの全命令を消して入れ直すので、`created_at` / `updated_at` もその国が確定した時刻にならない）
- `PUT /games/:game_uuid/orders` を受けたことがログに出ない（`eprintln!` はエラー時だけ）

次に同じ問い合わせが来たとき、「いつ・誰が・どの命令で確定したか（失敗したか）」を確かめられるようにしたい。
フロントでは、管理者モードの管理者が卓ごとに履歴を見られる「確定ログ」のページを作る（1 の履歴を 2 の API で返す）。

---

## 1. 命令の確定の履歴テーブルを足す【必須】

メイン DB に、追記だけの履歴テーブルを足す（名前は任せる。例：`order_submissions`）。
`PUT /games/:game_uuid/orders` を受けるたびに 1 行足す。**失敗したときも残す。**

| 列 | 内容 |
|---|---|
| `id` | 連番 |
| `game_uuid` | 卓 |
| `user_uuid` | 命令を確定したユーザー（視点変更中は切り替え先のユーザー） |
| `actor_user_uuid` | 実際に操作したユーザー（視点変更中の管理者。そうでなければ `user_uuid` と同じか NULL） |
| `power` | 担当国（分からないとき・担当国がないときは NULL） |
| `season` / `phase_kind` | リクエストボディの値（フロントが見ていたフェイズ） |
| `orders_json` | リクエストボディの `orders` をそのまま |
| `status` | 返した HTTP ステータス（200 / 400 / 403 / 409 など） |
| `error_code` | 失敗したときのエラーコード（成功なら NULL） |
| `created_at` | 受けた時刻 |

- 書き込みは、命令の確定と同じトランザクションでなくてよい。履歴の書き込みに失敗しても、命令の確定そのものは成功させる（`eprintln!` で出すだけ）。
- 認証に失敗したリクエスト（401）は残さなくてよい。
- 卓を消すときに一緒に消す処理があるなら、それに合わせる。

## 2. 履歴を返す API を足す【必須】

`GET /games/:game_uuid/order-submissions`

- **トークンの本人が管理者**のときだけ返す。そうでなければ `403`。
  - フロントは視点変更中でもこの API には `X-Impersonate-User-Name` を付けずに呼ぶ。付いていたときも、切り替え先ではなく本人で判定する。
- 卓が終わった後（感想戦・クローズ・中止）も返す。
- クエリ `season`（任意）：そのシーズンの履歴だけ返す（例：`1902s`）。省略時は全シーズン。
- 並び順は新しい順（`id` の降順）。ページングはいらない。

```json
{
  "submissions": [
    {
      "id": 123,
      "created_at": "2026-12-05 21:03:41",
      "user": { "username": "asagix", "global_name": "Asagi", "avatar_url": "https://..." },
      "actor": null,
      "power": "e",
      "season": "1902s",
      "phase_kind": "main",
      "status": 200,
      "error_code": null,
      "orders": [
        { "unit_power": "e", "unit_kind": "a", "location": "nwy", "order_kind": "move", "dest": "bel", "via_convoy": true },
        { "unit_power": "e", "unit_kind": "f", "location": "nth", "order_kind": "convoy", "target_location": "nwy", "target_dest": "bel" }
      ]
    }
  ]
}
```

| フィールド | 型 | 説明 |
|---|---|---|
| `id` | `number` | 履歴の連番 |
| `created_at` | `string` | 受けた時刻（JST、`"YYYY-MM-DD HH:mm:ss"`。秒まで） |
| `user` | `object` | 命令を確定したユーザー（`username` / `global_name` / `avatar_url`）。Discord のユーザー ID は返さない |
| `actor` | `object \| null` | 視点変更で実際に操作した管理者（形は `user` と同じ）。視点変更していなければ `null` |
| `power` | `string \| null` | 担当国。分からないときは `null` |
| `season` / `phase_kind` | `string` | リクエストボディの値（フロントが見ていたフェイズ） |
| `status` | `number` | 返した HTTP ステータス |
| `error_code` | `string \| null` | 失敗したときのエラーコード（`invalid_order` / `phase_conflict` など）。成功なら `null` |
| `orders` | `Order[] \| null` | 送られた命令（[命令の確定 API](../docs/api/games-game-uuid-orders__put.md) の `Order` と同じ形）。読めなかったときは `null` |

## 3. 標準出力にも 1 行出す【任意】

DB を見られないときのために、受けたときに 1 行出す。
例：`[orders] game=<uuid> user=<uuid> power=e season=1902s phase=main status=200 count=4`

- 命令の中身は出さなくてよい（中身は DB の履歴で見る）。

## 4. ドキュメント

- `docs/api/games-game-uuid-orders__put.md` に、確定のたびに履歴を残すこと（成功・失敗とも）を書く。
- `docs/api/games-game-uuid-order-submissions__get.md` を足す。
- `docs/database-operation.md` などに、履歴テーブルの説明と、調べるときの SQL の例を書く。

```sql
SELECT created_at, power, season, phase_kind, status, error_code, orders_json
FROM order_submissions
WHERE game_uuid = '<卓の UUID>'
ORDER BY id;
```

## 5. テスト

- 成功した確定で、履歴が 1 行増え、`status = 200` と送った命令が残る。
- 候補にない命令（400）、フェイズ違い（409）でも履歴が残り、命令そのものは変わらない。
- 視点変更中は、`user_uuid` が切り替え先、`actor_user_uuid` が管理者になる。
- 同じ国が 2 回確定すると、履歴が 2 行になる（上書きされない）。
- `GET /order-submissions`：管理者なら新しい順で返る。管理者でなければ 403（卓主・参加者でも 403）。
- `GET /order-submissions`：`season` を付けるとそのシーズンだけ返る。
- `GET /order-submissions`：`X-Impersonate-User-Name` が付いていても、トークンの本人が管理者なら返る。
