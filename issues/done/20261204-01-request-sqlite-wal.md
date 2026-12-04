# メイン DB を WAL モードにして、`database is locked` で全 API が 500 になるのを防いでほしい（修正の依頼）

本番で、命令画面を開いたときに `/api/me` などが次のエラーで 500 になった。

```
status: 500
code: 'pre_handler_failed'
game progression failed: repository error: repository unavailable: collect load game rows: database is locked
```

進行処理（pre_handler）は全 API の前に走る。そのため、ロックが数秒続くだけで、その間のリクエストがすべて失敗する。
メイン DB を WAL モードにして、読み込みがロックで止まらないようにしてほしい。

---

## 見立て（フロント側でコードを読んだ範囲）

### 今の設定

- メイン DB（`moe3.main.db`）は、`SqliteUserRepository` と `SqliteGameRepository` がそれぞれ別の接続で開いている（`server/src/api/router.rs:169-171`）。
- `journal_mode` を設定していないので、デフォルトの rollback journal モードで動いている。
- busy_timeout は rusqlite のデフォルトの 5 秒。

### 起きたこと

rollback journal モードでは、ある接続が書き込みを確定しようとすると、PENDING ロックを取って、ほかの読み込みが終わるのを待つ。
PENDING ロックがある間は、**新しい読み込みもすべて止まる**。

今回失敗したのは、卓用の接続での読み込み（`sqlite_game_repository.rs:626`）。これが 5 秒待って失敗するには、PENDING ロックが 5 秒以上続いている必要がある。
サーバー内の 2 本の接続だけでは、そうなる組み合わせは見当たらない。

- ユーザー用の接続の書き込みは、最終アクセス時刻の 1 行更新などで、すぐに終わる。
- 卓用の接続が読み込み中ならロックを持っているので、自分の次の読み込みは止まらない。
- 二重起動は `moe3.main.db.lock` で防いでいる。

エラーが出た後に本番機で `lsof moe3.main.db` を確かめたところ、開いていたのはサーバー本体だけだった。外部のツールで DB を開いた心当たりもない。

そのため、次の流れが一番ありそうだと見ている。

1. ユーザー用の接続が、毎リクエストの最終アクセス時刻の更新（`touch_last_access_at_by_access_token`）を確定する。
2. rollback journal モードでは、確定の間（ジャーナルの書き込み、fsync、本体の書き込み、fsync、ジャーナルの削除）ずっと EXCLUSIVE ロックを持つ。この間は、ほかの接続は読み込みもできない。
3. 本番機のディスクが何らかの理由で詰まり（VPS のストレージの遅延、同じ機械でのビルドやメモリ不足によるスワップなど）、fsync が 5 秒以上かかる。
4. 卓の読み込みが 5 秒待って `database is locked` になる。

まだ確かめていない。エラーが出た時刻に `failed to update last_access_at` のログが出ていないか、ディスクの状態がどうだったかは見ておいてほしい。
外部のツールが DB を読み込み中のまま開いていた場合も、同じ症状になる（サーバーの書き込みが PENDING ロックを取って待つ間、新しい読み込みがすべて止まる）。

原因がこの見立てと違っても、WAL モードなら読み込みが書き込みに止められなくなるので、同じ症状はほぼ起きなくなるはず。

## 1. メイン DB を WAL モードにする【必須】

- `SqliteGameRepository::new` と `SqliteUserRepository::new` で接続を開いた直後に、`PRAGMA journal_mode=WAL;` を実行する。
  - WAL はデータベースファイル単位で保存されるので、片方だけでも効く。ただ、起動順に頼らないよう、両方で実行してほしい。
- WAL で使う `synchronous` は `NORMAL` を推奨する（WAL ではこれで十分安全で、書き込みが速くなる）。ここは判断に任せる。
- テスト用の `new_in_memory` は WAL にできないので、そのままでよい。

## 2. メッセージ DB も WAL モードにする【任意】

`SqliteMessageRepository` は、操作のたびに `open_connection` で接続を開いている（`sqlite_message_repository.rs:830`）。
メッセージの書き込みと SSE の読み込みが重なるので、同じ理由で WAL にしておくとよい。
開くたびに PRAGMA を実行しても害はない。初期化のときに 1 回だけでもよい。

## 3. busy_timeout を延ばす【任意】

WAL にしても、書き込み同士は待ち合わせる。念のため、各接続の busy_timeout を 10〜15 秒程度に延ばすか検討してほしい。

## 4. 運用面の変更をドキュメントに書く【必須】

WAL にすると、運用で気をつける点が増える。README などに書いてほしい。

- `moe3.main.db-wal` と `moe3.main.db-shm` ができる。サーバーの動作中は、これらを消したり、DB ファイルだけをコピーしたりしてはいけない。
- 動作中にバックアップするときは、`sqlite3 moe3.main.db ".backup 退避先のファイル"` を使う。
- 本番の DB を sqlite3 やビューアで覗くことはできる。ただ、書き込み用のトランザクションを開いたままにすると、サーバーの書き込みが止まる。

## 5. テスト

- ファイルの DB で `new` したあと、`PRAGMA journal_mode` が `wal` になっている。
- 別の接続が書き込みトランザクションを確定前のまま持っていても、卓用の接続の読み込みが待たずに成功する（今回の症状の再現テスト）。
- 別の接続が読み込みトランザクションを開いたままでも、ユーザー用の接続の書き込みが待たずに成功する。
