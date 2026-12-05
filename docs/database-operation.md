# データベースの運用

## 概要

サーバーは 2 つの SQLite データベースを使う。

| DB | 既定のパス | 環境変数 | 内容 |
|---|---|---|---|
| メイン DB | `moe3.main.db` | `MAIN_DATABASE_PATH` | ユーザー・卓・局面・命令・命令の確定の履歴 |
| メッセージ DB | `moe3.messages.db` | `MESSAGES_DATABASE_PATH` | チャット・システム通知・既読の位置 |

どちらも **WAL モード**（`journal_mode=WAL`）で動かしている。

---

## 接続の設定

ファイルの DB を開くたびに、次の設定をする（`server/src/repositories/sqlite_connection.rs` の `configure_file_connection()`）。

| 設定 | 値 | 理由 |
|---|---|---|
| `journal_mode` | `WAL` | 読み込みが書き込みに止められないようにする。DB ファイルに保存される。 |
| `synchronous` | `NORMAL` | WAL ではこれで十分安全で、書き込みが速くなる。接続ごとの設定。 |
| `busy_timeout` | 15 秒 | WAL でも書き込み同士は待ち合わせるため、rusqlite の既定（5 秒）より長めに取る。接続ごとの設定。 |

### WAL にしている理由

rollback journal モード（SQLite の既定）では、ある接続が書き込みを確定しようとすると PENDING ロックを取り、ほかの読み込みが終わるのを待つ。PENDING ロックがある間は、**新しい読み込みもすべて止まる**。

外部のツール（sqlite3 CLI、DB ビューアなど）が読み込みトランザクションを開いたままにしていると、次のことが起きる。

1. サーバーが最終アクセス時刻を書き込もうとして PENDING ロックを取り、待ちに入る。
2. 全 API の前に走る進行処理（pre_handler）の卓の読み込みが、PENDING ロックで止まる。
3. `busy_timeout` が過ぎると `database is locked` になり、その間のすべての API が 500 になる。

WAL モードでは、読み込みは書き込みに止められず、書き込みも読み込みに止められない。そのため、この症状は起きない。

---

## 運用での注意

### `-wal` / `-shm` ファイル

WAL モードでは、DB ファイルの隣に次のファイルができる。

- `moe3.main.db-wal` / `moe3.main.db-shm`
- `moe3.messages.db-wal` / `moe3.messages.db-shm`

**サーバーの動作中は、これらを消してはいけない。** 確定済みのデータが `-wal` にだけ残っていることがあり、消すとデータが失われたり、DB が壊れたりする。

サーバーを正常に止めると、通常は `-wal` の内容が DB ファイルに書き戻される（ファイル自体は残ることがある）。

### バックアップ

**サーバーの動作中に、DB ファイルだけをコピーしてはいけない。** `-wal` にある内容が抜け落ちたり、書き込み途中の状態をコピーしたりする。

動作中にバックアップするときは、sqlite3 の `.backup` を使う。

```bash
sqlite3 moe3.main.db ".backup 退避先のファイル"
sqlite3 moe3.messages.db ".backup 退避先のファイル"
```

サーバーを止めてからファイルをコピーする場合は、`-wal` / `-shm` も含めてまとめてコピーする。

### 本番の DB を覗くとき

sqlite3 や DB ビューアで、動作中の DB を読むことはできる（WAL なのでサーバーの読み書きを止めない）。

ただし、次の点に気をつける。

- **書き込み用のトランザクションを開いたままにしない。** 書き込みは同時に 1 つしかできないため、サーバーの書き込みが止まり、`busy_timeout`（15 秒）を過ぎると API がエラーになる。
- 読み込みトランザクションを長時間開いたままにすると、チェックポイントが進まず `-wal` が大きくなり続ける。用が済んだら閉じる。
- DB ビューアには、開いている間ずっと書き込み用のトランザクションを持つものがある。本番ではなるべく読み取り専用で開く（例: `sqlite3 -readonly moe3.main.db`）。

### 置き場所

WAL は共有メモリ（`-shm`）を使うため、**ネットワークファイルシステム（NFS など）上には置けない**。ローカルのファイルシステムに置く。

---

## 命令の確定の履歴（`order_submissions`）

メイン DB の `order_submissions` に、[命令の確定 API](api/games-game-uuid-orders__put.md)（`PUT /games/:game_uuid/orders`）を受けるたびに 1 行足す（追記だけ。更新・削除はしない）。
成功したときも失敗したときも残す。認証に失敗したリクエスト（401）は残さない。

`game_phase_orders` は卓を保存するたびにそのフェイズの全命令を消して入れ直すため、履歴は残らず、`created_at` / `updated_at` もその国が確定した時刻にならない。
「確定したはずなのに前の命令で解決された」といった問い合わせは、この表で調べる。

| 列 | 内容 |
|---|---|
| `id` | 連番 |
| `game_uuid` | 卓の UUID |
| `user_uuid` | 命令を確定したユーザー（視点変更中は切り替え先のユーザー） |
| `actor_user_uuid` | 視点変更で実際に操作した管理者。視点変更していなければ NULL |
| `power` | 担当国の記号（`e` / `f` / `g` / `i` / `a` / `r` / `t`）。卓が無い・参加者でない・担当国がないときは NULL |
| `season` / `phase_kind` | リクエストボディの値（フロントが見ていたフェイズ） |
| `orders_json` | リクエストボディの `orders`（JSON。値の無いフィールドは省略） |
| `status` | 返した HTTP ステータス（200 / 400 / 403 / 404 / 409 / 500） |
| `error_code` | 失敗したときのエラーコード（`invalid_order` / `forbidden` / `not_found` / `phase_conflict` / `repository_error`）。成功なら NULL |
| `created_at` | 受けた時刻（**UTC**、RFC 3339。例：`2026-12-05T12:03:41.123456789+00:00`） |

- 卓を消す処理は無いため、履歴も消さない。
- 書き込みは命令の確定とは別に行う。書き込みに失敗しても命令の確定は成功し、標準エラー出力に `failed to record order submission: ...` が出る。
- 標準出力にも、受けるたびに `[orders] game=... user=... power=e season=1902s phase=main status=200 count=4` の形で 1 行出る（視点変更中は `actor=...`、失敗したときは `error=...` も付く）。DB を見られないときはこちらを探す。
- 管理者は API（[`GET /games/:game_uuid/order-submissions`](api/games-game-uuid-order-submissions__get.md)）でも見られる。

### 調べるときの SQL の例

卓の確定の履歴を古い順に見る。

```sql
SELECT created_at, power, season, phase_kind, status, error_code, orders_json
FROM order_submissions
WHERE game_uuid = '<卓の UUID>'
ORDER BY id;
```

ユーザー名と、時刻を JST で出す（特定の国・シーズンに絞る）。

```sql
SELECT s.id,
       datetime(s.created_at, '+9 hours') AS created_at_jst,
       u.username,
       a.username AS actor,
       s.power, s.season, s.phase_kind, s.status, s.error_code, s.orders_json
FROM order_submissions s
JOIN users u ON u.uuid = s.user_uuid
LEFT JOIN users a ON a.uuid = s.actor_user_uuid
WHERE s.game_uuid = '<卓の UUID>'
  AND s.power = 'e'
  AND s.season = '1902s'
ORDER BY s.id;
```

本番の DB は読み取り専用で開く（[本番の DB を覗くとき](#本番の-db-を覗くとき)）。

```bash
sqlite3 -readonly moe3.main.db
```
