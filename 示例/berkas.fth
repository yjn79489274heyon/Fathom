# Membaca berkas teks, lalu mengolahnya dengan fungsi dan perulangan.
# Jalankan dari direktori utama paket: ./解释器/可执行/fathomc run 示例/berkas.fth
tetapkan isi = baca("示例/berkas_data.txt")

cetak "isi berkas:"
cetak isi

# Menghitung baris: setiap karakter baris baru menutup satu baris berkas.
fungsi hitung_baris(teks) {
  tetapkan i = 0
  tetapkan baris = 0
  selama i < panjang(teks) {
    jika teks[i] == "\n" maka {
      ubah baris = baris + 1
    }
    ubah i = i + 1
  }
  kembalikan baris
}

# Setiap baris data berbentuk "simpul -> simpul"; hitung total simpul unik
# dengan memecah teks pada spasi dan tanda panah.
fungsi hitung_simpul(teks) {
  tetapkan i = 0
  tetapkan jumlah = 0
  selama i < panjang(teks) {
    jika teks[i] == "-" && i + 1 < panjang(teks) && teks[i + 1] == ">" maka {
      ubah jumlah = jumlah + 1
    }
    ubah i = i + 1
  }
  kembalikan jumlah * 2
}

cetak "jumlah baris: " + teks(hitung_baris(isi))
cetak "perkiraan simpul: " + teks(hitung_simpul(isi))
cetak "panjang isi: " + teks(panjang(isi))
