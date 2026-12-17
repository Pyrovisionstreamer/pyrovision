package ca.pyrovision.tv.core.computers;

import java.io.ByteArrayInputStream;
import java.security.cert.CertificateEncodingException;
import java.security.cert.CertificateException;
import java.security.cert.CertificateFactory;
import java.security.cert.X509Certificate;
import java.util.LinkedList;
import java.util.List;
import java.util.Locale;

import ca.pyrovision.tv.core.LimeLog;
import ca.pyrovision.tv.core.nvstream.http.ComputerDetails;
import ca.pyrovision.tv.core.nvstream.http.NvHTTP;

import android.content.ContentValues;
import android.content.Context;
import android.database.Cursor;
import android.database.sqlite.SQLiteDatabase;

import org.json.JSONException;
import org.json.JSONObject;

public class ComputerDatabaseManager {
    private static final String COMPUTER_DB_NAME = "computers4.db";
    private static final String COMPUTER_TABLE_NAME = "Computers";
    private static final String COMPUTER_UUID_COLUMN_NAME = "UUID";
    private static final String COMPUTER_NAME_COLUMN_NAME = "ComputerName";
    private static final String ADDRESSES_COLUMN_NAME = "Addresses";
    private interface AddressFields {
        String LOCAL = "local";
        String REMOTE = "remote";
        String MANUAL = "manual";
        String IPv6 = "ipv6";

        String ADDRESS = "address";
        String PORT = "port";
    }

    private static final String MAC_ADDRESS_COLUMN_NAME = "MacAddress";
    private static final String SERVER_CERT_COLUMN_NAME = "ServerCert";

    private static SavedPcsOps OPS;
    private static ca.pyrovision.tv.SavedPcsDb.Owner<SQLiteDatabase> OWNER;

    private static synchronized ca.pyrovision.tv.SavedPcsDb.Owner<SQLiteDatabase> owner(Context app) {
        if (OWNER == null) {
            OPS = new SavedPcsOps(app);
            OWNER = new ca.pyrovision.tv.SavedPcsDb.Owner<>(OPS);
        }
        return OWNER;
    }

    private final ca.pyrovision.tv.SavedPcsDb.Owner<SQLiteDatabase> owner;
    private final java.util.concurrent.atomic.AtomicBoolean closed = new java.util.concurrent.atomic.AtomicBoolean();

    public ComputerDatabaseManager(Context c) {
        Context app = c.getApplicationContext() != null ? c.getApplicationContext() : c;
        owner = owner(app);
        owner.acquire();
    }

    private SQLiteDatabase db() {
        if (closed.get()) throw new IllegalStateException("this ComputerDatabaseManager is closed");
        return owner.current();
    }

    private void pyroQueryFailed(SQLiteDatabase db, RuntimeException e) {
        owner.queryFailed(db, e);
    }

    public void close() {
        if (closed.compareAndSet(false, true)) {
            owner.release();
        }
    }

    private static final class SavedPcsOps implements ca.pyrovision.tv.SavedPcsDb.Ops<SQLiteDatabase> {
        private final Context app;
        private final ca.pyrovision.tv.SavedPcsFiles files;

        SavedPcsOps(Context app) {
            this.app = app;
            this.files = new ca.pyrovision.tv.SavedPcsFiles(app.getDatabasePath(COMPUTER_DB_NAME), this::log);
        }

        private java.io.File file(String suffix) {
            return new java.io.File(app.getDatabasePath(COMPUTER_DB_NAME).getPath() + suffix);
        }

        @Override
        public SQLiteDatabase openFile() {
            SQLiteDatabase db = app.openOrCreateDatabase(COMPUTER_DB_NAME, 0, null,
                    dbObj -> LimeLog.warning("Pyrovision: SQLite reports " + COMPUTER_DB_NAME + " corrupt"));
            try {
                initializeDb(app, db, false);
                return db;
            } catch (RuntimeException e) {
                db.close();
                throw e;
            }
        }

        @Override
        public SQLiteDatabase openMemory() {
            SQLiteDatabase db = SQLiteDatabase.create(null);
            initializeDb(app, db, true);
            return db;
        }

        @Override
        public boolean isOpen(SQLiteDatabase db) {
            return db.isOpen();
        }

        @Override
        public void close(SQLiteDatabase db) {
            try {
                db.close();
            } catch (RuntimeException ignored) {
            }
        }

        @Override
        public ca.pyrovision.tv.SavedPcsDb.Kind kind(RuntimeException e) {
            if (e instanceof android.database.sqlite.SQLiteDatabaseCorruptException) {
                return ca.pyrovision.tv.SavedPcsDb.Kind.CORRUPT;
            }
            if (e instanceof android.database.sqlite.SQLiteFullException
                    || ca.pyrovision.tv.Diagnostics.freeMb(app) == 0) {
                return ca.pyrovision.tv.SavedPcsDb.Kind.FULL;
            }
            return ca.pyrovision.tv.SavedPcsDb.Kind.OTHER;
        }

        @Override
        public ca.pyrovision.tv.SavedPcsDb.Check check() {
            SQLiteDatabase ro = null;
            try {
                ro = SQLiteDatabase.openDatabase(file("").getPath(), null, SQLiteDatabase.OPEN_READONLY, dbObj -> { });
                java.util.List<String> rows = new java.util.ArrayList<>();
                try (Cursor c = ro.rawQuery("PRAGMA integrity_check(20)", null)) {
                    while (c.moveToNext()) {
                        rows.add(c.getString(0));
                    }
                }
                ca.pyrovision.tv.SavedPcsDb.Check result = ca.pyrovision.tv.SavedPcsDb.classifyIntegrity(rows);
                if (result != ca.pyrovision.tv.SavedPcsDb.Check.OK) {
                    log("computers4.db integrity_check: " + rows);
                }
                return result;
            } catch (android.database.sqlite.SQLiteDatabaseCorruptException e) {
                return ca.pyrovision.tv.SavedPcsDb.Check.CORRUPT;
            } catch (RuntimeException e) {
                return ca.pyrovision.tv.SavedPcsDb.Check.OK;
            } finally {
                if (ro != null) close(ro);
            }
        }

        @Override
        public ca.pyrovision.tv.SavedPcsDb.Reindex reindex() {
            if (!files.keepEvidence()) {
                return ca.pyrovision.tv.SavedPcsDb.Reindex.COULD_NOT_RUN;
            }
            SQLiteDatabase rw = null;
            try {
                rw = SQLiteDatabase.openDatabase(file("").getPath(), null, SQLiteDatabase.OPEN_READWRITE, dbObj -> { });
                rw.execSQL("REINDEX");
                java.util.List<String> rows = new java.util.ArrayList<>();
                try (Cursor c = rw.rawQuery("PRAGMA integrity_check(20)", null)) {
                    while (c.moveToNext()) {
                        rows.add(c.getString(0));
                    }
                }
                if (ca.pyrovision.tv.SavedPcsDb.classifyIntegrity(rows) == ca.pyrovision.tv.SavedPcsDb.Check.OK) {
                    return ca.pyrovision.tv.SavedPcsDb.Reindex.HEALED;
                }
                log("computers4.db integrity_check after REINDEX: " + rows);
                return ca.pyrovision.tv.SavedPcsDb.Reindex.STILL_CORRUPT;
            } catch (android.database.sqlite.SQLiteDatabaseCorruptException e) {
                log("computers4.db REINDEX: " + e.getClass().getName() + ": " + e.getMessage());
                return ca.pyrovision.tv.SavedPcsDb.Reindex.STILL_CORRUPT;
            } catch (RuntimeException e) {
                ca.pyrovision.tv.SavedPcsDb.Reindex r = ca.pyrovision.tv.SavedPcsDb.reindexFailure(e);
                Throwable cause = e.getCause();
                log("computers4.db REINDEX: " + e.getClass().getName() + ": " + e.getMessage()
                        + (cause != null ? " (" + cause.getClass().getName() + ": " + cause.getMessage() + ")" : "")
                        + "; " + r);
                return r;
            } finally {
                if (rw != null) close(rw);
            }
        }

        @Override
        public long nowMs() {
            return android.os.SystemClock.elapsedRealtime();
        }

        @Override
        public boolean setAside() {
            return files.setAside(System.currentTimeMillis());
        }

        @Override
        public void restore() {
            files.restore();
        }

        @Override
        public void sleep(long ms) {
            android.os.SystemClock.sleep(ms);
        }

        @Override
        public void log(String event) {
            ca.pyrovision.tv.Diagnostics.note(app, event);
        }
    }

    private static void initializeDb(Context c, SQLiteDatabase computerDb, boolean pyroInMemory) {
        computerDb.execSQL(String.format((Locale)null,
                "CREATE TABLE IF NOT EXISTS %s(%s TEXT PRIMARY KEY, %s TEXT NOT NULL, %s TEXT NOT NULL, %s TEXT, %s TEXT)",
                COMPUTER_TABLE_NAME, COMPUTER_UUID_COLUMN_NAME, COMPUTER_NAME_COLUMN_NAME,
                ADDRESSES_COLUMN_NAME, MAC_ADDRESS_COLUMN_NAME, SERVER_CERT_COLUMN_NAME));

        if (pyroInMemory) {
            return;
        }

        List<ComputerDetails> oldComputers = LegacyDatabaseReader.migrateAllComputers(c);
        for (ComputerDetails computer : oldComputers) {
            insert(computerDb, computer);
        }
        oldComputers = LegacyDatabaseReader2.migrateAllComputers(c);
        for (ComputerDetails computer : oldComputers) {
            insert(computerDb, computer);
        }
        oldComputers = LegacyDatabaseReader3.migrateAllComputers(c);
        for (ComputerDetails computer : oldComputers) {
            insert(computerDb, computer);
        }
    }

    public void deleteComputer(ComputerDetails details) {
        SQLiteDatabase db = null;
        try {
            db = db();
            db.delete(COMPUTER_TABLE_NAME, COMPUTER_UUID_COLUMN_NAME+"=?", new String[]{details.uuid});
        } catch (android.database.SQLException | IllegalStateException e) {
            pyroQueryFailed(db, e);
        }
    }

    public static JSONObject tupleToJson(ComputerDetails.AddressTuple tuple) throws JSONException {
        if (tuple == null) {
            return null;
        }

        JSONObject json = new JSONObject();
        json.put(AddressFields.ADDRESS, tuple.address);
        json.put(AddressFields.PORT, tuple.port);

        return json;
    }

    public static ComputerDetails.AddressTuple tupleFromJson(JSONObject json, String name) throws JSONException {
        if (!json.has(name)) {
            return null;
        }

        JSONObject address = json.getJSONObject(name);
        return new ComputerDetails.AddressTuple(
                address.getString(AddressFields.ADDRESS), address.getInt(AddressFields.PORT));
    }

    public boolean updateComputer(ComputerDetails details) {
        SQLiteDatabase db = null;
        try {
            db = db();
            return insert(db, details);
        } catch (android.database.SQLException | IllegalStateException e) {
            pyroQueryFailed(db, e);
            return false;
        }
    }

    private static boolean insert(SQLiteDatabase computerDb, ComputerDetails details) {
        ContentValues values = new ContentValues();
        values.put(COMPUTER_UUID_COLUMN_NAME, details.uuid);
        values.put(COMPUTER_NAME_COLUMN_NAME, details.name);

        try {
            JSONObject addresses = new JSONObject();
            addresses.put(AddressFields.LOCAL, tupleToJson(details.localAddress));
            addresses.put(AddressFields.REMOTE, tupleToJson(details.remoteAddress));
            addresses.put(AddressFields.MANUAL, tupleToJson(details.manualAddress));
            addresses.put(AddressFields.IPv6, tupleToJson(details.ipv6Address));
            values.put(ADDRESSES_COLUMN_NAME, addresses.toString());
        } catch (JSONException e) {
            throw new RuntimeException(e);
        }

        values.put(MAC_ADDRESS_COLUMN_NAME, details.macAddress);
        try {
            if (details.serverCert != null) {
                values.put(SERVER_CERT_COLUMN_NAME, details.serverCert.getEncoded());
            }
            else {
                values.put(SERVER_CERT_COLUMN_NAME, (byte[])null);
            }
        } catch (CertificateEncodingException e) {
            values.put(SERVER_CERT_COLUMN_NAME, (byte[])null);
            e.printStackTrace();
        }
        return -1 != computerDb.insertWithOnConflict(COMPUTER_TABLE_NAME, null, values, SQLiteDatabase.CONFLICT_REPLACE);
    }

    private ComputerDetails getComputerFromCursor(Cursor c) {
        ComputerDetails details = new ComputerDetails();

        details.uuid = c.getString(0);
        details.name = c.getString(1);
        try {
            JSONObject addresses = new JSONObject(c.getString(2));
            details.localAddress = tupleFromJson(addresses, AddressFields.LOCAL);
            details.remoteAddress = tupleFromJson(addresses, AddressFields.REMOTE);
            details.manualAddress = tupleFromJson(addresses, AddressFields.MANUAL);
            details.ipv6Address = tupleFromJson(addresses, AddressFields.IPv6);
        } catch (JSONException e) {
            throw new RuntimeException(e);
         }

        if (details.remoteAddress != null) {
            details.externalPort = details.remoteAddress.port;
        }
        else {
            details.externalPort = NvHTTP.DEFAULT_HTTP_PORT;
        }

        details.macAddress = c.getString(3);

        try {
            byte[] derCertData = c.getBlob(4);

            if (derCertData != null) {
                details.serverCert = (X509Certificate) CertificateFactory.getInstance("X.509")
                        .generateCertificate(new ByteArrayInputStream(derCertData));
            }
        } catch (CertificateException e) {
            e.printStackTrace();
        }

        details.state = ComputerDetails.State.UNKNOWN;

        return details;
    }

    public List<ComputerDetails> getAllComputers() {
        LinkedList<ComputerDetails> computerList = new LinkedList<>();
        SQLiteDatabase db = null;
        try {
            db = db();
            try (final Cursor c = db.rawQuery("SELECT * FROM "+COMPUTER_TABLE_NAME, null)) {
                while (c.moveToNext()) {
                    ComputerDetails d = pyroRow(c);
                    if (d != null) {
                        computerList.add(d);
                    }
                }
            }
        } catch (android.database.SQLException | IllegalStateException e) {
            pyroQueryFailed(db, e);
        }
        return computerList;
    }

    private ComputerDetails pyroRow(Cursor c) {
        try {
            return getComputerFromCursor(c);
        } catch (android.database.SQLException | IllegalStateException e) {
            throw e;
        } catch (RuntimeException e) {
            LimeLog.warning("Pyrovision: skipping a saved PC that can't be read: " + e);
            return null;
        }
    }

    public ComputerDetails getComputerByName(String name) {
        SQLiteDatabase db = null;
        try {
            db = db();
            try (final Cursor c = db.query(
                    COMPUTER_TABLE_NAME, null, COMPUTER_NAME_COLUMN_NAME+"=?",
                    new String[]{ name }, null, null, null)
            ) {
                if (!c.moveToFirst()) {
                    return null;
                }

                return pyroRow(c);
            }
        }
        catch (android.database.SQLException | IllegalStateException e) {
            pyroQueryFailed(db, e);
            return null;
        }
    }

    public ComputerDetails getComputerByUUID(String uuid) {
        SQLiteDatabase db = null;
        try {
            db = db();
            try (final Cursor c = db.query(
                    COMPUTER_TABLE_NAME, null, COMPUTER_UUID_COLUMN_NAME+"=?",
                    new String[]{ uuid }, null, null, null)
            ) {
                if (!c.moveToFirst()) {
                    return null;
                }

                return pyroRow(c);
            }
        }
        catch (android.database.SQLException | IllegalStateException e) {
            pyroQueryFailed(db, e);
            return null;
        }
    }
}
