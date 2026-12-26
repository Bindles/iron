//! Media adapter behavior tests: policy, upload, variants, signed URLs and reset.

use conformance_fixture::build_app;
use iron::{Application, Request, Status};
use serde_json::{json, Value};

async fn json_call(app: &Application, request: Request) -> (Status, Value) {
    let response = app.call(request).await;
    let body = serde_json::from_str(&response.body_string()).unwrap_or(Value::Null);
    (response.status, body)
}

fn json_request(method: &str, path: &str, value: Value) -> Request {
    let request = match method {
        "POST" => Request::post(path),
        "PUT" => Request::put(path),
        "DELETE" => Request::delete(path),
        _ => Request::get(path),
    };
    request
        .header("content-type", "application/json")
        .header("accept", "application/json")
        .body(value.to_string())
}

const CAT_KEY: &str = "media/image/caad98d6482634ec-cat-photo.png";
const THUMB_PAYLOAD: &str = "v1.7b226b6579223a226d656469612f696d6167652f636161643938643634383236333465632d6361742d70686f746f2e706e67222c22657870697265735f6174223a313736373232353730302c2276617269616e74223a227468756d62227d";
const THUMB_SIGNATURE: &str = "2f30197141bf30abda15ce559e2c3d44ead3c4fe6b51c66d0e3f6879c31d6190";

fn default_policy() -> Value {
    json!({
        "policy": {
            "max_bytes": 20 * 1024 * 1024,
            "allowed": [
                "application/pdf",
                "image/avif",
                "image/gif",
                "image/jpeg",
                "image/png",
                "image/webp",
                "text/csv",
                "text/plain"
            ]
        }
    })
}

#[tokio::test]
async fn media_adapter_uploads_variants_signs_verifies_and_resets() {
    let app = build_app(true).unwrap();

    let (status, policy) = json_call(&app, Request::get("/media/policy")).await;
    assert_eq!(status, Status::OK);
    assert_eq!(policy, default_policy());

    let (status, invalid) = json_call(
        &app,
        json_request(
            "PUT",
            "/media/policy",
            json!({ "max_bytes": 0, "allowed": [] }),
        ),
    )
    .await;
    assert_eq!(status, Status::BAD_REQUEST);
    assert_eq!(invalid["error"], "the upload limit must be positive");

    let (status, normalized) = json_call(
        &app,
        json_request(
            "PUT",
            "/media/policy",
            json!({
                "max_bytes": 8,
                "allowed": ["Image/PNG; q=1", " image/png", "text/plain"]
            }),
        ),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(
        normalized,
        json!({ "policy": { "max_bytes": 8, "allowed": ["image/png", "text/plain"] } })
    );

    let (status, too_large) = json_call(
        &app,
        json_request(
            "POST",
            "/media/assets",
            json!({
                "file_name": "big.png",
                "content_type": "image/png",
                "size": 9,
                "data": "123456789"
            }),
        ),
    )
    .await;
    assert_eq!(status, Status::BAD_REQUEST);
    assert_eq!(too_large["error"], "the upload is 9 bytes; the limit is 8");

    let upload = json!({
        "file_name": "Cat Photo.PNG",
        "content_type": "image/png",
        "size": 5,
        "data": "hello"
    });
    let (status, created) =
        json_call(&app, json_request("POST", "/media/assets", upload.clone())).await;
    assert_eq!(status, Status::CREATED);
    assert_eq!(created["asset"]["key"], CAT_KEY);
    assert_eq!(created["asset"]["kind"], "image");

    let (status, repeated) = json_call(&app, json_request("POST", "/media/assets", upload)).await;
    assert_eq!(status, Status::OK);
    assert_eq!(repeated["asset"]["key"], CAT_KEY);

    let (status, variant) = json_call(
        &app,
        json_request(
            "POST",
            "/media/variants",
            json!({
                "key": CAT_KEY,
                "name": "thumb",
                "width": 160,
                "height": 120,
                "mode": "fit"
            }),
        ),
    )
    .await;
    assert_eq!(status, Status::CREATED);
    assert_eq!(
        variant["asset"]["variants"],
        json!([{ "name": "thumb", "width": 160, "height": 120, "mode": "fit" }])
    );

    let (status, duplicate) = json_call(
        &app,
        json_request(
            "POST",
            "/media/variants",
            json!({
                "key": CAT_KEY,
                "name": "thumb",
                "width": 100,
                "height": 100,
                "mode": "fill"
            }),
        ),
    )
    .await;
    assert_eq!(status, Status::CONFLICT);
    assert_eq!(duplicate["error"], "the variant `thumb` is already present");

    let (status, signed) = json_call(
        &app,
        json_request(
            "POST",
            "/media/signed-urls",
            json!({ "key": CAT_KEY, "expires_at": 1_767_225_700i64, "variant": "thumb" }),
        ),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(signed["signed_url"]["payload"], THUMB_PAYLOAD);
    assert_eq!(signed["signed_url"]["signature"], THUMB_SIGNATURE);

    let verify = json!({ "payload": THUMB_PAYLOAD, "signature": THUMB_SIGNATURE });
    let (status, verified) = json_call(
        &app,
        json_request("POST", "/media/signed-urls/verify", verify.clone()),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(
        verified,
        json!({
            "verified": true,
            "key": CAT_KEY,
            "expires_at": 1_767_225_700i64,
            "variant": "thumb"
        })
    );

    let (status, wrong) = json_call(
        &app,
        json_request(
            "POST",
            "/media/signed-urls/verify",
            json!({ "payload": THUMB_PAYLOAD, "signature": "00" }),
        ),
    )
    .await;
    assert_eq!(status, Status::BAD_REQUEST);
    assert_eq!(wrong["error"], "the media signature is invalid");

    let (status, _) = json_call(
        &app,
        json_request("POST", "/__conformance/clock", json!({ "advance": 100 })),
    )
    .await;
    assert_eq!(status, Status::OK);
    let (status, expired) = json_call(
        &app,
        json_request("POST", "/media/signed-urls/verify", verify),
    )
    .await;
    assert_eq!(status, Status::BAD_REQUEST);
    assert_eq!(
        expired["error"],
        "the payload expired at 1767225700; now is 1767225700"
    );

    let (status, removed) = json_call(
        &app,
        json_request("DELETE", &format!("/media/assets/{CAT_KEY}"), Value::Null),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(removed, json!({ "removed": true }));
    let (status, missing) = json_call(&app, Request::get(format!("/media/assets/{CAT_KEY}"))).await;
    assert_eq!(status, Status::NOT_FOUND);
    assert_eq!(
        missing["error"],
        format!("asset `{CAT_KEY}` does not exist")
    );

    let (status, _) = json_call(&app, Request::post("/__conformance/reset")).await;
    assert_eq!(status, Status::OK);
    let (status, policy) = json_call(&app, Request::get("/media/policy")).await;
    assert_eq!(status, Status::OK);
    assert_eq!(policy, default_policy());
    let (status, assets) = json_call(&app, Request::get("/media/assets")).await;
    assert_eq!(status, Status::OK);
    assert_eq!(assets, json!({ "assets": [] }));
}
