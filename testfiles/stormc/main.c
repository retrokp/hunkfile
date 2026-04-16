/* this source file uses ISO-8859-1 encoding */

int func1(void);
int func2(void);
extern const char const_char_data[];
extern int global_int;
extern char global_char;
extern char *global_str;
extern char global_bss_any[];
int hello1(int x);
int hello2(int x);

int main(void)
{
    global_int = 12;
    global_char = const_char_data[1];
    global_str[0] = 'x';
    global_bss_any[0] = 99;
    hello1(1);
    hello2(2);
    func1();
    func2();
    return 0;
}
