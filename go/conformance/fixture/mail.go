package fixture

import (
	"context"

	"github.com/Bindles/iron/go/auth"
)

// fixtureMailer writes auth mail into the fixture mails table using the test
// clock. It never sends mail over the network.
type fixtureMailer struct {
	fixture *Fixture
}

func (m *fixtureMailer) Deliver(_ context.Context, email auth.Email) error {
	f := m.fixture
	if f == nil {
		return nil
	}
	f.mu.Lock()
	defer f.mu.Unlock()
	table, err := tableByName("mails")
	if err != nil {
		return err
	}
	row := map[string]any{
		"from_address": "noreply@example.com",
		"to_address":   email.To,
		"subject":      email.Subject,
		"body":         email.Body,
		"created_at":   FormatUTC(f.clock),
	}
	f.insertRowLocked(table, row)
	return nil
}

func (f *Fixture) mailRowsLocked() []map[string]any {
	table, err := tableByName("mails")
	if err != nil {
		return []map[string]any{}
	}
	rows := make([]map[string]any, 0, len(f.data[table.Name]))
	for _, row := range f.data[table.Name] {
		rows = append(rows, cloneRow(row))
	}
	sortRows(table, rows, nil)
	return rows
}

// Mailbox returns every mails row ordered by id ascending.
func (f *Fixture) Mailbox() []map[string]any {
	f.mu.Lock()
	defer f.mu.Unlock()
	return f.mailRowsLocked()
}

// ClearMail removes every mails row and returns how many rows were removed.
func (f *Fixture) ClearMail() int {
	f.mu.Lock()
	defer f.mu.Unlock()
	cleared := len(f.data["mails"])
	f.data["mails"] = []map[string]any{}
	return cleared
}
