package auth

import (
	"context"
	"sync"
	"testing"
)

// BenchmarkCurrentUser is the per-request session check. It includes the
// session map reads, the store lookup, the timeout check and the safe user
// projection. Setup and password hashing are outside the timer.
func BenchmarkCurrentUser(b *testing.B) {
	ctx := context.Background()
	a, err := New(DefaultConfig())
	if err != nil {
		b.Fatal(err)
	}
	if _, err := a.Register(ctx, "bench@example.com", password, password); err != nil {
		b.Fatal(err)
	}
	sess := serviceSession(a)
	if _, err := a.SignIn(ctx, "bench@example.com", password, false, "203.0.113.10", sess); err != nil {
		b.Fatal(err)
	}

	b.ReportAllocs()
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		user, err := a.CurrentUser(ctx, sess)
		if err != nil || user == nil {
			b.Fatalf("CurrentUser: user=%v err=%v", user, err)
		}
	}
}

// BenchmarkCurrentUserParallel shows the read path under concurrent requests.
// The memory store uses an RWMutex, so session checks do not serialize behind
// each other.
func BenchmarkCurrentUserParallel(b *testing.B) {
	ctx := context.Background()
	a, err := New(DefaultConfig())
	if err != nil {
		b.Fatal(err)
	}
	if _, err := a.Register(ctx, "bench@example.com", password, password); err != nil {
		b.Fatal(err)
	}
	sess := serviceSession(a)
	if _, err := a.SignIn(ctx, "bench@example.com", password, false, "203.0.113.10", sess); err != nil {
		b.Fatal(err)
	}

	b.ReportAllocs()
	b.ResetTimer()
	var report sync.Once
	b.RunParallel(func(pb *testing.PB) {
		for pb.Next() {
			user, err := a.CurrentUser(ctx, sess)
			if err != nil || user == nil {
				report.Do(func() {
					b.Errorf("CurrentUser: user=%v err=%v", user, err)
				})
				return
			}
		}
	})
}

// BenchmarkPasswordSignIn includes the deliberate Argon2id cost. It is here to
// keep that cost visible, not to imply the framework can make it cheap.
func BenchmarkPasswordSignIn(b *testing.B) {
	ctx := context.Background()
	a, err := New(DefaultConfig())
	if err != nil {
		b.Fatal(err)
	}
	if _, err := a.Register(ctx, "bench@example.com", password, password); err != nil {
		b.Fatal(err)
	}

	b.ReportAllocs()
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		sess := serviceSession(a)
		if _, err := a.SignIn(ctx, "bench@example.com", password, false, "203.0.113.10", sess); err != nil {
			b.Fatal(err)
		}
	}
}
